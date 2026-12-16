use super::{Ledger, Receiver, Result, Totals, Worker};
#[derive(Debug)]
pub struct History {
    pub id: String,
    pub created_utc: String,
    pub source: &'static str,
    pub period: Option<(String, String)>,
    pub original: Totals,
    pub current: Totals,
    pub skipped: usize,
    pub has_next_page: bool,
}
fn add(t: &mut Totals, kind: String, fen: i64) {
    t.record(&kind, fen);
}
#[derive(Debug, Default)]
pub struct ImportOverview {
    pub month: String,
    pub sources: std::collections::BTreeMap<&'static str, usize>,
    pub other: usize,
    pub recent: Vec<History>,
}
fn source(code: Option<&str>) -> &'static str {
    match code {
        Some("wechat") => "微信支付",
        Some("alipay") => "支付宝",
        Some("ledger-v1") => "账本模板",
        Some("export-v1" | "export-v2") => "账本回导",
        _ => "未知格式",
    }
}
impl Worker {
    pub fn import_overview(&self) -> Result<Receiver<Result<ImportOverview>>> {
        self.with_ledger(|db| db.import_overview("now").map_err(|e| e.to_string()))
    }
    pub fn history(&self, page: u32) -> Result<Receiver<Result<Vec<History>>>> {
        self.with_ledger(move |db| db.history(page).map_err(|e| e.to_string()))
    }
}
impl Ledger {
    fn import_overview(&self, now: &str) -> rusqlite::Result<ImportOverview> {
        let month: String =
            self.0
                .query_row("SELECT strftime('%Y-%m',?1,'localtime')", [now], |r| {
                    r.get(0)
                })?;
        let mut result = ImportOverview {
            recent: self.history_limit(0, 4)?,
            ..Default::default()
        };
        let mut q=self.0.prepare("SELECT e.origin,b.statement_format,count(*) FROM entries e LEFT JOIN import_rows r ON r.entry_id=e.id LEFT JOIN import_batches b ON b.id=r.batch_id WHERE e.deleted_at IS NULL AND e.occurred_day BETWEEN ?1||'-01' AND ?1||'-31' GROUP BY e.origin,b.statement_format")?;
        let mut rows = q.query([&month])?;
        while let Some(row) = rows.next()? {
            let count: i64 = row.get(2)?;
            let n = usize::try_from(count)
                .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(2, count))?;
            if row.get::<_, String>(0)? == "import" {
                *result
                    .sources
                    .entry(source(row.get::<_, Option<String>>(1)?.as_deref()))
                    .or_default() += n;
            } else {
                result.other += n;
            }
        }
        result.month = month;
        Ok(result)
    }
    pub(super) fn history(&self, page: u32) -> rusqlite::Result<Vec<History>> {
        self.history_limit(i64::from(page) * 20, 20)
    }
    fn history_limit(&self, offset: i64, limit: i64) -> rusqlite::Result<Vec<History>> {
        let has_next_page: bool = self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM import_batches LIMIT 1 OFFSET ?1)",
            [offset + limit],
            |r| r.get(0),
        )?;
        let mut q=self.0.prepare("WITH page AS (SELECT id,created_at,statement_format,rowid AS seq FROM import_batches ORDER BY created_at DESC,rowid DESC LIMIT ?2 OFFSET ?1)
 SELECT p.id,p.created_at,r.kind,r.amount_fen,e.kind,e.amount_fen,r.entry_id IS NULL,p.statement_format,r.occurred_day FROM page p JOIN import_rows r ON r.batch_id=p.id LEFT JOIN entries e ON e.id=r.entry_id AND e.deleted_at IS NULL ORDER BY p.created_at DESC,p.seq DESC,r.source_line")?;
        let mut rows = q.query([offset, limit])?;
        let mut result: Vec<History> = Vec::new();
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            if result.last().is_none_or(|h| h.id != id) {
                result.push(History {
                    id,
                    created_utc: r.get(1)?,
                    source: source(r.get::<_, Option<String>>(7)?.as_deref()),
                    period: None,
                    original: Totals::default(),
                    current: Totals::default(),
                    skipped: 0,
                    has_next_page,
                });
            }
            let h = result.last_mut().unwrap();
            if r.get::<_, bool>(6)? {
                h.skipped += 1;
                continue;
            }
            let day: String = r.get(8)?;
            match &mut h.period {
                None => h.period = Some((day.clone(), day)),
                Some((start, end)) => {
                    if day < *start {
                        *start = day;
                    } else if day > *end {
                        *end = day;
                    }
                }
            }
            add(&mut h.original, r.get(2)?, r.get(3)?);
            if let Some(kind) = r.get(4)? {
                add(&mut h.current, kind, r.get(5)?);
            }
        }
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        import::{ledger_v1, read_csv},
        storage::Change,
    };
    #[test]
    fn history_next_requires_another_batch() {
        let path = super::super::tests::temp();
        let mut db = Ledger::open(&path).unwrap();
        for i in 0..41 {
            let csv = format!(
                "账本流水-v1\n账户标识,交易号,日期,收支,金额（元）,分类,备注,状态\nQA,T{i},2024-03-01,支出,1.00,餐饮,测试,成功\n"
            );
            let c = ledger_v1(&read_csv(csv.as_bytes()).unwrap())
                .unwrap()
                .remove(0);
            let crate::import::Outcome::Ready(e) = c.state else {
                panic!()
            };
            db.post_batch(&super::super::Batch {
                id: format!("page{i}"),
                format: None,
                file_digest: None,
                revision: db.revision().unwrap(),
                rows: vec![super::super::Posting {
                    source_category: None,
                    event: None,
                    line: c.line as i64,
                    account: c.account,
                    external_id: c.external_id,
                    action: Ok(e),
                }],
            })
            .unwrap();
            if i == 40 {
                let summary = db.import_overview("2024-03-15").unwrap();
                assert_eq!(summary.sources["未知格式"], 41);
                assert_eq!(summary.recent.len(), 4);
                assert_eq!(summary.recent[0].id, "page40");
                assert!(db.import_overview("2024-04-15").unwrap().sources.is_empty());
            }
            if matches!(i, 19 | 20 | 39 | 40) {
                let page = if i < 39 { 0 } else { 1 };
                let rows = db.history(page).unwrap();
                assert_eq!(rows.len(), 20);
                assert_eq!(rows[0].has_next_page, i == 20 || i == 40);
                assert_eq!(
                    db.history(page + 1).unwrap().len(),
                    usize::from(rows[0].has_next_page)
                );
            }
        }
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn history_tracks_edits_and_deletions() {
        let path = super::super::tests::temp();
        let mut db = Ledger::open(&path).unwrap();
        let rows = ledger_v1(&read_csv(&include_bytes!("../ledger-v1.csv")[..]).unwrap()).unwrap();
        let batch = super::super::Batch {
            id: "sample".into(),
            format: None,
            file_digest: None,
            revision: 0,
            rows: rows
                .into_iter()
                .map(|c| super::super::Posting {
                    source_category: None,
                    event: None,
                    line: c.line as i64,
                    account: c.account,
                    external_id: c.external_id,
                    action: match c.state {
                        crate::import::Outcome::Ready(e) => Ok(e),
                        _ => Err("跳过".into()),
                    },
                })
                .collect(),
        };
        db.post_batch(&batch).unwrap();
        for row in db.recent().unwrap() {
            if row.income {
                db.apply(Change::Delete(row)).unwrap()
            } else {
                let mut e = row.entry.clone();
                e.fen = 222;
                db.apply(Change::Replace(row, e)).unwrap()
            }
        }
        assert!(db.import_overview("2024-03-15").unwrap().sources.is_empty());
        let h = db.history(0).unwrap().pop().unwrap();
        assert_eq!(h.period, Some(("2024-02-29".into(), "2024-03-01".into())));
        assert_eq!(h.source, "未知格式");
        assert_eq!(
            (
                h.original.count,
                h.original.income,
                h.original.expense,
                h.skipped
            ),
            (2, 900001, 1230, 1)
        );
        assert_eq!(
            (h.current.count, h.current.income, h.current.expense),
            (1, 0, 222)
        );
        assert!(db.history(1).unwrap().is_empty());
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}
