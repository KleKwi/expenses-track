use super::{Ledger, Receiver, Result, Totals, Worker};
#[derive(Debug)]
pub struct History {
    pub id: String,
    pub created_utc: String,
    pub original: Totals,
    pub current: Totals,
    pub skipped: usize,
}
fn add(t: &mut Totals, kind: String, fen: i64) {
    t.count += 1;
    if kind == "income" {
        t.income += i128::from(fen)
    } else if kind == "refund" {
        t.expense -= i128::from(fen)
    } else if kind == "expense" {
        t.expense += i128::from(fen)
    }
}
impl Worker {
    pub fn history(&self, page: u32) -> Result<Receiver<Result<Vec<History>>>> {
        self.with_ledger(move |db| db.history(page).map_err(|e| e.to_string()))
    }
}
impl Ledger {
    fn history(&self, page: u32) -> rusqlite::Result<Vec<History>> {
        let mut q=self.0.prepare("WITH page AS (SELECT id,created_at,rowid AS seq FROM import_batches ORDER BY created_at DESC,rowid DESC LIMIT 20 OFFSET ?1)
 SELECT p.id,p.created_at,r.kind,r.amount_fen,e.kind,e.amount_fen,r.entry_id IS NULL FROM page p JOIN import_rows r ON r.batch_id=p.id LEFT JOIN entries e ON e.id=r.entry_id AND e.deleted_at IS NULL ORDER BY p.created_at DESC,p.seq DESC,r.source_line")?;
        let mut rows = q.query([i64::from(page) * 20])?;
        let mut result: Vec<History> = Vec::new();
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            if result.last().is_none_or(|h| h.id != id) {
                result.push(History {
                    id,
                    created_utc: r.get(1)?,
                    original: Totals::default(),
                    current: Totals::default(),
                    skipped: 0,
                });
            }
            let h = result.last_mut().unwrap();
            if r.get::<_, bool>(6)? {
                h.skipped += 1;
                continue;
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
    fn history_tracks_edits_and_deletions() {
        let path = super::super::tests::temp();
        let mut db = Ledger::open(&path).unwrap();
        let rows = ledger_v1(&read_csv(&include_bytes!("../ledger-v1.csv")[..]).unwrap()).unwrap();
        let batch = super::super::Batch {
            id: "sample".into(),
            revision: 0,
            rows: rows
                .into_iter()
                .map(|c| super::super::Posting {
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
        let h = db.history(0).unwrap().pop().unwrap();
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
