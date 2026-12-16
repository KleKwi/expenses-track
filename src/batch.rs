use super::{Entry, Ledger, Result};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportEvent {
    Transfer,
    Refund(Option<(String, String)>),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posting {
    pub source_category: Option<String>,
    pub event: Option<ImportEvent>,
    pub line: i64,
    pub account: String,
    pub external_id: String,
    pub action: std::result::Result<Entry, String>,
}
#[derive(Debug, Clone)]
pub struct Batch {
    pub format: Option<crate::import::StatementFormat>,
    pub file_digest: Option<[u8; 32]>,
    pub id: String,
    pub revision: i64,
    pub rows: Vec<Posting>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Receipt {
    Committed,
    Replayed,
}

fn read_rows(db: &Connection, id: &str) -> rusqlite::Result<Vec<Posting>> {
    let mut q=db.prepare("SELECT source_line,account,external_id,reason,kind,amount_fen,occurred_day,category,note,original_account,original_external_id,merchant,occurred_time,source_category FROM import_rows WHERE batch_id=?1 ORDER BY source_line")?;
    q.query_map([id], |r| {
        let reason: String = r.get(3)?;
        Ok(Posting {
            source_category: r.get(13)?,
            event: match r.get::<_, Option<String>>(4)?.as_deref() {
                Some("transfer") => Some(ImportEvent::Transfer),
                Some("refund") => Some(ImportEvent::Refund(
                    r.get::<_, Option<String>>(9)?.zip(r.get(10)?),
                )),
                _ => None,
            },
            line: r.get(0)?,
            account: r.get(1)?,
            external_id: r.get(2)?,
            action: if reason.is_empty() {
                Ok(Entry {
                    merchant: r.get(11)?,
                    occurred_time: r.get(12)?,
                    income: r.get::<_, String>(4)? == "income",
                    fen: r.get(5)?,
                    day: r.get(6)?,
                    category: r.get(7)?,
                    note: r.get(8)?,
                })
            } else {
                Err(reason)
            },
        })
    })?
    .collect()
}
pub(super) fn find_file(db: &Connection, digest: &[u8; 32]) -> Result<Option<String>> {
    db.query_row(
        "SELECT id FROM import_batches WHERE file_digest=?1",
        [digest.as_slice()],
        |r| r.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}
impl Ledger {
    pub fn batch_rows(&self, id: &str) -> Result<Vec<Posting>> {
        read_rows(&self.0, id).map_err(|e| e.to_string())
    }
    pub fn post_batch(&mut self, b: &Batch) -> Result<Receipt> {
        if b.id.trim().is_empty()
            || b.rows.len() > crate::import::MAX_ROWS
            || !b.rows.iter().any(|p| p.action.is_ok())
            || b.rows.windows(2).any(|p| p[0].line >= p[1].line)
        {
            return Err("批次无有效交易或源行顺序错误".into());
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let previous = tx
            .query_row(
                "SELECT base_revision,file_digest,statement_format FROM import_batches WHERE id=?1",
                [&b.id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<Vec<u8>>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((rev, digest, format)) = previous {
            return if rev == b.revision
                && format.as_deref() == b.format.map(|f| f.code())
                && digest.as_deref() == b.file_digest.as_ref().map(|d| d.as_slice())
                && read_rows(&tx, &b.id).map_err(|e| e.to_string())? == b.rows
            {
                Ok(Receipt::Replayed)
            } else {
                Err("批次编号已用于其他内容".into())
            };
        }
        if let Some(digest) = &b.file_digest
            && let Some(id) = find_file(&tx, digest)?
        {
            return Err(format!("文件已导入，请查看历史批次 {id}"));
        }
        if tx
            .execute(
                "UPDATE ledger_meta SET revision=revision+1 WHERE singleton=1 AND revision=?1",
                [b.revision],
            )
            .map_err(|e| e.to_string())?
            != 1
        {
            return Err("账本已变化，请重新预览".into());
        }
        insert_rows(&tx, b).map_err(|e| format!("导入未完成：{e}"))?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Receipt::Committed)
    }
}
fn insert_rows(db: &Connection, b: &Batch) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO import_batches(id,template,base_revision,file_digest,statement_format) VALUES(?1,'ledger-v1',?2,?3,?4)",
        params![b.id, b.revision,b.file_digest.as_ref().map(|d|d.as_slice()),b.format.map(|f|f.code())],
    )?;
    let mut entry=db.prepare("INSERT INTO entries(id,kind,amount_fen,occurred_day,category_id,note,origin,original_id,merchant,occurred_time) VALUES(coalesce(?6,lower(hex(randomblob(16)))),?1,?2,?3,(SELECT id FROM categories WHERE direction=CASE WHEN ?1='income' THEN 'income' ELSE 'expense' END AND name=?4 AND active=1),?5,'import',?7,?8,?9) RETURNING id")?;
    let mut snapshot=db.prepare("INSERT INTO import_rows(batch_id,source_line,account,external_id,entry_id,reason,kind,amount_fen,occurred_day,category,note,original_account,original_external_id,merchant,occurred_time,source_category) VALUES(?1,?2,?3,?4,?5,'',?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)")?;
    let mut skip=db.prepare("INSERT INTO import_rows(batch_id,source_line,account,external_id,reason) VALUES(?1,?2,?3,?4,?5)")?;
    // 原单先写入，回执仍按源行号读取。
    let linked = |p: &&Posting| matches!(p.event, Some(ImportEvent::Refund(Some(_))));
    for p in b
        .rows
        .iter()
        .filter(|p| !linked(p))
        .chain(b.rows.iter().filter(linked))
    {
        if p.source_category.is_some()
            && (p.action.is_err() || p.event.is_some() || p.account == super::transfer::LOCAL)
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        if p.event.is_some() && p.action.is_err() {
            return Err(rusqlite::Error::InvalidQuery);
        }
        match &p.action {
            Ok(e) => {
                let (kind, parent) = match &p.event {
                    None => (if e.income { "income" } else { "expense" }, None),
                    Some(ImportEvent::Transfer) if !e.income && e.category.is_empty() => {
                        ("transfer", None)
                    }
                    Some(ImportEvent::Refund(key)) if !e.income => ("refund", key.as_ref()),
                    _ => return Err(rusqlite::Error::InvalidQuery),
                };
                let original_id:Option<String>=match parent {
None=>None,
Some((account,id)) if account==super::transfer::LOCAL=>Some(id.clone()),
Some((account,id))=>Some(db.query_row("SELECT entry_id FROM import_rows WHERE account=?1 AND external_id=?2 AND entry_id IS NOT NULL AND account<>'' AND external_id<>''",params![account,id],|r|r.get(0))?),
};
                // Reuse the local ID, with the primary key as a transactional last defence.
                let local = (p.account == super::transfer::LOCAL).then_some(&p.external_id);
                if local.is_some() && p.external_id.trim().is_empty() {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                let id: String = entry.query_row(
                    params![
                        kind,
                        e.fen,
                        e.day,
                        e.category,
                        e.note,
                        local,
                        original_id,
                        e.merchant,
                        e.occurred_time
                    ],
                    |r| r.get(0),
                )?;
                snapshot.execute(params![
                    b.id,
                    p.line,
                    p.account,
                    p.external_id,
                    id,
                    kind,
                    e.fen,
                    e.day,
                    e.category,
                    e.note,
                    parent.map(|x| &x.0),
                    parent.map(|x| &x.1),
                    e.merchant,
                    e.occurred_time,
                    p.source_category
                ])?;
            }
            Err(reason) => {
                skip.execute(params![b.id, p.line, p.account, p.external_id, reason])?;
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linked_batch_reorders_and_replays() {
        let path = super::super::tests::temp();
        let mut db = Ledger::open(&path).unwrap();
        let make = |line: i64, event: Option<ImportEvent>| Posting {
            source_category: None,
            line,
            account: "source".into(),
            external_id: line.to_string(),
            action: Ok(Entry {
                merchant: None,
                occurred_time: None,
                income: false,
                day: "2026-01-01".into(),
                category: if event == Some(ImportEvent::Transfer) {
                    String::new()
                } else {
                    "交通".into()
                },
                fen: 100,
                note: String::new(),
            }),
            event,
        };
        let mut b = Batch {
            id: "events".into(),
            format: None,
            file_digest: None,
            revision: 0,
            rows: vec![
                make(
                    1,
                    Some(ImportEvent::Refund(Some(("source".into(), "9".into())))),
                ),
                make(2, Some(ImportEvent::Transfer)),
                make(3, None),
            ],
        };
        assert!(db.post_batch(&b).is_err());
        assert_eq!(db.revision().unwrap(), 0);
        b.rows[0].event = Some(ImportEvent::Refund(Some(("source".into(), "3".into()))));
        assert_eq!(db.post_batch(&b).unwrap(), Receipt::Committed);
        drop(db);
        let mut db = Ledger::open(&path).unwrap();
        assert_eq!(db.batch_rows("events").unwrap(), b.rows);
        assert_eq!(db.post_batch(&b).unwrap(), Receipt::Replayed);
        let all = db.search(&Default::default()).unwrap();
        assert_eq!((all.count, all.expense, all.transfers), (3, 0, 100));
        b.rows[0].event = Some(ImportEvent::Refund(None));
        assert!(db.post_batch(&b).is_err());
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn failed_second_row_restart_and_double_submit() {
        let path = super::super::tests::temp();
        let mut db = Ledger::open(&path).unwrap();
        let batch = Batch {
            id: "restart-test".into(),
            format: Some(crate::import::StatementFormat::Wechat),
            file_digest: Some([7; 32]),
            revision: 0,
            rows: (1..=3)
                .map(|line| Posting {
                    source_category: None,
                    line,
                    event: None,
                    account: "wechat:pay".into(),
                    external_id: line.to_string(),
                    action: Ok(Entry {
                        merchant: Some("地铁".into()),
                        occurred_time: Some("09:01:02".into()),
                        income: false,
                        day: "2026-01-01".into(),
                        fen: 100 + line,
                        category: "交通".into(),
                        note: String::new(),
                    }),
                })
                .collect(),
        };
        db.0.execute_batch("CREATE TEMP TRIGGER fail_second BEFORE INSERT ON import_rows WHEN NEW.source_line=2 AND (SELECT count(*) FROM import_rows)=1 BEGIN SELECT RAISE(ABORT,'injected second row'); END;").unwrap();
        assert!(
            db.post_batch(&batch)
                .unwrap_err()
                .contains("injected second row")
        );
        drop(db);
        let db = Ledger::open(&path).unwrap();
        assert_eq!(db.revision().unwrap(), 0);
        for table in ["entries", "import_batches", "import_rows"] {
            assert_eq!(
                db.0.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        drop(db);
        let worker = crate::storage::Worker::start(path.clone()).unwrap();
        let first = worker.post_batch(batch.clone()).unwrap();
        let second = worker.post_batch(batch.clone()).unwrap();
        drop(first); // Simulate a lost acknowledgement.
        assert_eq!(second.recv().unwrap().unwrap(), Receipt::Replayed);
        worker.shutdown().unwrap();
        let mut db = Ledger::open(&path).unwrap();
        assert_eq!(db.batch_rows(&batch.id).unwrap(), batch.rows);
        assert_eq!(find_file(&db.0, &[7; 32]).unwrap(), Some(batch.id.clone()));
        let mut changed = batch.clone();
        changed.format = Some(crate::import::StatementFormat::Alipay);
        assert!(db.post_batch(&changed).unwrap_err().contains("批次编号"));
        changed.format = batch.format;
        changed.file_digest = Some([8; 32]);
        assert!(db.post_batch(&changed).unwrap_err().contains("批次编号"));
        let mut repeated = batch.clone();
        repeated.id = "another".into();
        repeated.revision = 1;
        assert!(
            db.post_batch(&repeated)
                .unwrap_err()
                .contains("restart-test")
        );
        assert_eq!(db.post_batch(&batch).unwrap(), Receipt::Replayed);
        assert_eq!(db.revision().unwrap(), 1);
        assert_eq!(db.recent().unwrap().len(), 3);
        drop(db);
        std::fs::remove_file(path.with_extension("lock")).unwrap();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn atomic_batch_and_exact_replay() {
        let path = super::super::tests::temp();
        let mut db = Ledger::open(&path).unwrap();
        let p = Posting {
            source_category: None,
            event: None,
            line: 3,
            account: "a".into(),
            external_id: "001".into(),
            action: Ok(Entry {
                merchant: None,
                occurred_time: None,
                income: false,
                fen: 101,
                day: "2024-02-29".into(),
                category: "交通".into(),
                note: "车费".into(),
            }),
        };
        let mut b = Batch {
            id: "first".into(),
            format: None,
            file_digest: None,
            revision: 0,
            rows: vec![p.clone(), Posting { line: 4, ..p }],
        };
        assert!(db.post_batch(&b).unwrap_err().contains("UNIQUE"));
        assert_eq!(db.revision().unwrap(), 0);
        assert!(db.recent().unwrap().is_empty());
        assert!(db.batch_rows(&b.id).unwrap().is_empty());
        b.rows[1].action = Err("重复".into());
        assert_eq!(db.post_batch(&b).unwrap(), Receipt::Committed);
        drop(db);
        let mut db = Ledger::open(&path).unwrap();
        assert_eq!(db.batch_rows(&b.id).unwrap(), b.rows);
        assert_eq!(db.post_batch(&b).unwrap(), Receipt::Replayed);
        b.rows[0].action.as_mut().unwrap().fen += 1;
        assert!(db.post_batch(&b).unwrap_err().contains("其他内容"));
        b.id = "second".into();
        assert!(db.post_batch(&b).unwrap_err().contains("重新预览"));
        b.revision = 1;
        assert!(db.post_batch(&b).unwrap_err().contains("UNIQUE"));
        assert_eq!(db.revision().unwrap(), 1);
        assert_eq!(db.recent().unwrap().len(), 1);
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}
