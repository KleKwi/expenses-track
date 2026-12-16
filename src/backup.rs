use super::{Connection, IMPORT_SCHEMA, Ledger, OpenFlags, Result};
use std::{fs, path::Path};
const META: &str = "CREATE TABLE snapshot_info(singleton INTEGER PRIMARY KEY CHECK(singleton=1),created TEXT NOT NULL,token TEXT NOT NULL) STRICT;";
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub created: String,
    pub count: i64,
    pub revision: i64,
    token: String,
}
pub(super) fn schema(db: &Connection) -> rusqlite::Result<Vec<(String, String, String, String)>> {
    db.prepare("SELECT type,name,tbl_name,coalesce(sql,'') FROM sqlite_schema ORDER BY type,name")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect()
}
fn validate(db: &Connection) -> rusqlite::Result<Snapshot> {
    let expected = Connection::open_in_memory()?;
    expected.execute_batch(include_str!("../migrations/0001_init.sql"))?;
    expected.execute_batch(IMPORT_SCHEMA)?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version >= 3 {
        expected.execute_batch(super::EVENT_SCHEMA)?;
    }
    if version >= 4 {
        expected.execute_batch(super::IMPORT_EVENTS)?;
    }
    if version >= 5 {
        expected.execute_batch(super::DIGEST_SCHEMA)?;
    }
    if version >= 6 {
        expected.execute_batch(super::FORMAT_SCHEMA)?;
    }
    if version >= 7 {
        expected.execute_batch(super::DETAILS_SCHEMA)?;
    }
    if version >= 8 {
        expected.execute_batch(super::IDS_SCHEMA)?;
    }
    if version >= 9 {
        expected.execute_batch(super::SOURCE_CATEGORY_SCHEMA)?;
    }
    expected.execute_batch(META)?;
    let number = |sql| db.query_row(sql, [], |r| r.get::<_, i64>(0));
    if number("PRAGMA application_id")? != 1163415635
        || !matches!(version, 2..=9)
        || schema(db)? != schema(&expected)?
        || db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok"
        || db.prepare("PRAGMA foreign_key_check")?.exists([])?
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    db.query_row("SELECT created,token,revision,(SELECT count(*) FROM entries WHERE deleted_at IS NULL) FROM snapshot_info s CROSS JOIN ledger_meta m WHERE s.singleton=1 AND m.singleton=1 AND currency='CNY' AND datetime(created)=created AND length(token)=32 AND token NOT GLOB '*[^0-9a-f]*'",[],|r|Ok(Snapshot{created:r.get(0)?,token:r.get(1)?,revision:r.get(2)?,count:r.get(3)?}))
}
impl Snapshot {
    pub fn inspect(path: &Path) -> Result<Self> {
        let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| "无法只读打开备份")?;
        db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;")
            .map_err(|e| e.to_string())?;
        let tx = db.transaction().map_err(|e| e.to_string())?;
        validate(&tx).map_err(|_| "备份损坏、结构不匹配或版本不受支持".into())
    }
}
struct Temporary(std::path::PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
// Only copy data from verified tables. Never install the external schema in the live ledger.
fn replace(db: &mut Connection, stage: &Connection, revision: i64) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if tx.execute(
        "UPDATE ledger_meta SET revision=revision+1 WHERE singleton=1 AND revision=?1",
        [revision],
    )? != 1
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let tables = [
        "categories",
        "entries",
        "bill_ids",
        "operations",
        "import_batches",
        "import_rows",
    ];
    for name in tables.iter().rev() {
        tx.execute(&format!("DELETE FROM {name}"), [])?;
    }
    for name in tables {
        // Exclude the generated direction column; insert parents before linked refunds.
        let sql = if name == "bill_ids" {
            "SELECT id FROM bill_ids EXCEPT SELECT id FROM entries".to_owned()
        } else if name == "entries" {
            "SELECT id,kind,amount_fen,occurred_day,category_id,note,origin,version,created_at,updated_at,deleted_at,original_id,merchant,occurred_time FROM entries ORDER BY original_id IS NOT NULL".to_owned()
        } else {
            format!("SELECT * FROM {name}")
        };
        let mut read = stage.prepare(&sql)?;
        let columns = read.column_count();
        let placeholders = vec!["?"; columns].join(",");
        let mut insert = tx.prepare(&format!("INSERT INTO {name} VALUES({placeholders})"))?;
        let mut cursor = read.query([])?;
        while let Some(row) = cursor.next()? {
            let values = (0..columns)
                .map(|i| row.get::<_, rusqlite::types::Value>(i))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if insert.execute(rusqlite::params_from_iter(values))? != 1 {
                return Err(rusqlite::Error::InvalidQuery);
            }
        }
    }
    if tx.prepare("PRAGMA foreign_key_check")?.exists([])?
        || tx.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok"
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    tx.commit()
}
impl Ledger {
    pub fn restore(&mut self, source: &Path, confirmed: &Snapshot, safety: &Path) -> Result<()> {
        let mut input = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| "无法打开备份")?;
        input
            .execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;")
            .map_err(|e| e.to_string())?;
        let read = input.transaction().map_err(|e| e.to_string())?;
        if validate(&read).as_ref().ok() != Some(confirmed) {
            return Err("备份已变化或损坏，请重新核对".into());
        }
        let original = self
            .snapshot(safety)
            .map_err(|e| format!("无法生成安全副本：{e}"))?;
        // An empty SQLite filename creates a private, automatically removed temporary database.
        let mut stage = Connection::open("").map_err(|e| e.to_string())?;
        stage
            .execute_batch("PRAGMA trusted_schema=OFF")
            .map_err(|e| e.to_string())?;
        {
            let backup =
                rusqlite::backup::Backup::new(&read, &mut stage).map_err(|e| e.to_string())?;
            if !matches!(backup.step(-1), Ok(rusqlite::backup::StepResult::Done)) {
                return Err("无法暂存备份，请检查磁盘空间".into());
            }
        }
        if validate(&stage).as_ref().ok() != Some(confirmed) {
            return Err("临时账本校验失败".into());
        }
        let v = stage
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        if v < 9 {
            stage
                .execute_batch("PRAGMA foreign_keys=OFF")
                .map_err(|e| e.to_string())?;
            if v == 2 {
                stage
                    .execute_batch(super::EVENT_SCHEMA)
                    .map_err(|e| format!("暂存备份升级失败：{e}"))?;
            }
            if v < 4 {
                stage
                    .execute_batch(super::IMPORT_EVENTS)
                    .map_err(|e| format!("暂存备份升级失败：{e}"))?;
            }
            if v < 5 {
                stage
                    .execute_batch(super::DIGEST_SCHEMA)
                    .map_err(|e| format!("暂存备份升级失败：{e}"))?;
            }
            if v < 6 {
                stage
                    .execute_batch(super::FORMAT_SCHEMA)
                    .map_err(|e| format!("暂存备份升级失败：{e}"))?;
            }
            if v < 7 {
                stage
                    .execute_batch(super::DETAILS_SCHEMA)
                    .map_err(|e| e.to_string())?;
            }
            if v < 8 {
                stage
                    .execute_batch(super::IDS_SCHEMA)
                    .map_err(|e| format!("暂存备份升级失败：{e}"))?;
            }
            stage
                .execute_batch(super::SOURCE_CATEGORY_SCHEMA)
                .map_err(|e| format!("暂存备份升级失败：{e}"))?;
            if validate(&stage).as_ref().ok() != Some(confirmed) {
                return Err("升级后的备份校验失败".into());
            }
        }
        replace(&mut self.0, &stage, original.revision).map_err(|e| {
            if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull) {
                "账本存储空间不足，恢复未完成。请核对账本和安全副本，释放空间后再试。".to_owned()
            } else {
                format!("恢复未能确认，请核对账本及安全副本：{e}")
            }
        })
    }
    pub fn snapshot(&self, path: &Path) -> Result<Snapshot> {
        let token: String = self
            .0
            .query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let staging = path.with_file_name(format!(".expenses-{token}.tmp"));
        fs::File::create_new(&staging).map_err(|e| e.to_string())?;
        let tmp = Temporary(staging);
        self.0
            .backup("main", &tmp.0, None::<fn(rusqlite::backup::Progress)>)
            .map_err(|e| e.to_string())?;
        {
            let db = Connection::open_with_flags(&tmp.0, OpenFlags::SQLITE_OPEN_READ_WRITE)
                .map_err(|e| e.to_string())?;
            let mode: String = db
                .query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            if mode != "delete" {
                return Err("无法生成独立备份".into());
            }
            db.execute_batch(META).map_err(|e| e.to_string())?;
            db.execute(
                "INSERT INTO snapshot_info VALUES(1,CURRENT_TIMESTAMP,?1)",
                [&token],
            )
            .map_err(|e| e.to_string())?;
        }
        let info = Snapshot::inspect(&tmp.0)?;
        if info.token != token || info.revision != self.revision().map_err(|e| e.to_string())? {
            return Err("备份期间账本已变更".into());
        }
        fs::OpenOptions::new()
            .write(true)
            .open(&tmp.0)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        fs::hard_link(&tmp.0, path)
            .map_err(|e| format!("备份未发布，请选择未占用的本地 NTFS 路径：{e}"))?;
        Ok(info)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{Entry, tests::temp};
    #[test]
    fn rejected_snapshot_preserves_live_entry_and_receipt_after_reopen() {
        for future in [false, true] {
            let (p, source, safety) = (temp(), temp(), temp());
            let mut db = Ledger::open(&p).unwrap();
            let confirmed = db.snapshot(&source).unwrap();
            let entry = Entry {
                merchant: None,
                occurred_time: None,
                income: false,
                day: "2026-01-02".into(),
                category: "餐饮".into(),
                fen: 567,
                note: "原账".into(),
            };
            db.save("original", &entry).unwrap();
            if future {
                Connection::open(&source)
                    .unwrap()
                    .execute_batch("PRAGMA user_version=999")
                    .unwrap();
            } else {
                fs::OpenOptions::new()
                    .write(true)
                    .open(&source)
                    .unwrap()
                    .set_len(512)
                    .unwrap();
            }
            let bytes = fs::read(&source).unwrap();
            assert!(Snapshot::inspect(&source).is_err());
            assert_eq!(
                db.restore(&source, &confirmed, &safety).unwrap_err(),
                "备份已变化或损坏，请重新核对"
            );
            assert!(!safety.exists());
            assert_eq!(fs::read(&source).unwrap(), bytes);
            drop(db);
            let mut db = Ledger::open(&p).unwrap();
            assert_eq!(db.revision().unwrap(), 1);
            let rows = db.recent().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].fen, 567);
            assert_eq!(rows[0].note, "原账");
            db.save("original", &entry).unwrap();
            assert_eq!(db.revision().unwrap(), 1);
            assert_eq!(db.recent().unwrap().len(), 1);
            drop(db);
            for path in [p, source] {
                fs::remove_file(path).unwrap();
            }
        }
    }
    #[test]
    fn restore_full_rolls_back_and_retries_after_reopen() {
        let large = temp();
        let source = temp();
        let p = temp();
        let safety = temp();
        let retry = temp();
        let fixture = Ledger::open(&large).unwrap();
        fixture
            .0
            .execute_batch(
                "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<1000)
          INSERT INTO entries(id,kind,amount_fen,occurred_day,category_id,note)
          SELECT printf('sample-%d',n),'expense',100,'2026-01-01',
          (SELECT id FROM categories WHERE name='餐饮' AND direction='expense'),'午餐' FROM seq",
            )
            .unwrap();
        let info = fixture.snapshot(&source).unwrap();
        drop(fixture);
        let mut db = Ledger::open(&p).unwrap();
        let entry = Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            day: "2026-01-02".into(),
            category: "餐饮".into(),
            fen: 567,
            note: "原账".into(),
        };
        db.save("original", &entry).unwrap();
        // Limit only the destination connection; never fill the host volume.
        let pages: i64 =
            db.0.query_row("PRAGMA page_count", [], |r| r.get(0))
                .unwrap();
        let limit: i64 =
            db.0.query_row(&format!("PRAGMA max_page_count={pages}"), [], |r| r.get(0))
                .unwrap();
        assert_eq!(limit, pages);
        let err = db.restore(&source, &info, &safety).unwrap_err();
        assert!(err.contains("空间不足"), "{err}");
        drop(db);
        assert_eq!(Snapshot::inspect(&source).unwrap(), info);
        assert_eq!(Snapshot::inspect(&safety).unwrap().count, 1);
        let mut db = Ledger::open(&p).unwrap();
        assert_eq!(db.revision().unwrap(), 1);
        let all = db.search(&Default::default()).unwrap();
        assert_eq!((all.count, all.expense), (1, 567));
        db.save("original", &entry).unwrap();
        assert_eq!(db.revision().unwrap(), 1);
        db.restore(&source, &info, &retry).unwrap();
        drop(db);
        let db = Ledger::open(&p).unwrap();
        let all = db.search(&Default::default()).unwrap();
        assert_eq!((all.count, all.expense), (1000, 100000));
        assert_eq!(db.revision().unwrap(), 2);
        drop(db);
        for file in [large, source, p, safety, retry] {
            fs::remove_file(file).unwrap();
        }
    }
    #[test]
    fn failed_safety_copy_preserves_current_ledger_after_restart() {
        let p = temp();
        let source = temp();
        let dir = temp();
        fs::create_dir(&dir).unwrap();
        let occupied = dir.join("occupied.db");
        fs::write(&occupied, b"keep").unwrap();
        let mut db = Ledger::open(&p).unwrap();
        let info = db.snapshot(&source).unwrap();
        let bytes = fs::read(&source).unwrap();
        let entry = Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            day: "2026-01-02".into(),
            category: "餐饮".into(),
            fen: 1234,
            note: "备份后新增".into(),
        };
        db.save("after", &entry).unwrap();
        for safety in [dir.join("missing").join("safe.db"), occupied.clone()] {
            let err = db.restore(&source, &info, &safety).unwrap_err();
            assert!(err.starts_with("无法生成安全副本"), "{err}");
            drop(db);
            assert_eq!(fs::read(&source).unwrap(), bytes);
            assert_eq!(fs::read(&occupied).unwrap(), b"keep");
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
            db = Ledger::open(&p).unwrap();
            assert_eq!(db.revision().unwrap(), 1);
            let rows = db.recent().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].fen, 1234);
            db.save("after", &entry).unwrap();
            assert_eq!(db.revision().unwrap(), 1);
        }
        drop(db);
        for file in [p, source, occupied] {
            fs::remove_file(file).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn restore_preserves_receipts_and_rolls_back_failure() {
        let p = temp();
        let source = temp();
        let safe = temp();
        let mut db = Ledger::open(&p).unwrap();
        let e = Entry {
            merchant: Some("面馆".into()),
            occurred_time: Some("12:30:59".into()),
            income: false,
            day: "2026-01-02".into(),
            category: "餐饮".into(),
            fen: 999,
            note: "午饭".into(),
        };
        db.save("a", &e).unwrap();
        let info = db.snapshot(&source).unwrap();
        db.save("b", &e).unwrap();
        assert!(db.restore(&source, &info, &source).is_err());
        assert_eq!(db.recent().unwrap().len(), 2);
        let mut wrong = info.clone();
        wrong.token.clear();
        assert!(db.restore(&source, &wrong, &safe).is_err());
        assert!(!safe.exists());
        db.0.execute_batch("CREATE TEMP TRIGGER fail_restore BEFORE INSERT ON operations BEGIN SELECT RAISE(ABORT,'fixture'); END").unwrap();
        let failed = temp();
        let err = db.restore(&source, &info, &failed).unwrap_err();
        assert!(err.contains("fixture"), "{err}");
        assert_eq!(db.revision().unwrap(), 2);
        assert_eq!(db.recent().unwrap().len(), 2);
        db.0.execute_batch("DROP TRIGGER fail_restore").unwrap();
        db.restore(&source, &info, &safe).unwrap();
        assert!(
            db.0.query_row(
                "SELECT merchant='面馆' AND occurred_time='12:30:59' FROM entries",
                [],
                |r| r.get::<_, bool>(0)
            )
            .unwrap()
        );
        assert_eq!(Snapshot::inspect(&safe).unwrap().count, 2);
        drop(db);
        let mut db = Ledger::open(&p).unwrap();
        db.save("a", &e).unwrap();
        assert_eq!(db.revision().unwrap(), 3);
        assert_eq!(db.recent().unwrap().len(), 1);
        assert_eq!(db.recent().unwrap()[0].fen, 999);
        drop(db);
        for path in [p, source, safe, failed] {
            fs::remove_file(path).unwrap()
        }
    }
    #[test]
    fn upgrade_old_ledger_and_restore_legacy_snapshot() {
        let root = temp();
        fs::create_dir(&root).unwrap();
        let p = root.join("ledger.db");
        let source = root.join("old.sqlite");
        let old = Connection::open(&p).unwrap();
        old.execute_batch(include_str!("../migrations/0001_init.sql"))
            .unwrap();
        old.execute_batch(IMPORT_SCHEMA).unwrap();
        old.execute_batch("INSERT INTO categories VALUES('c','expense','餐饮','餐饮',1);INSERT INTO entries(id,kind,amount_fen,occurred_day,category_id,note) VALUES('p','expense',500,'2026-10-01','c','');INSERT INTO operations(operation_id,result_id) VALUES('op','p');").unwrap();
        let legacy = Ledger(old);
        let info = legacy.snapshot(&source).unwrap();
        drop(legacy);
        let mut db = Ledger::open(&p).unwrap();
        assert_eq!(
            db.0.query_row("PRAGMA foreign_keys", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert!(
            fs::read_dir(&root)
                .unwrap()
                .flatten()
                .any(|f| f.file_name().to_string_lossy().contains("pre-v3-"))
        );
        db.0.execute_batch("INSERT INTO entries(id,kind,amount_fen,occurred_day,category_id,note,original_id) VALUES('a','refund',200,'2026-11-01','c','','p')").unwrap();
        let safety = root.join("safety.db");
        db.restore(&source, &info, &safety).unwrap();
        assert_eq!(db.recent().unwrap().len(), 1);
        assert_eq!(Snapshot::inspect(&source).unwrap(), info);
        let newer = Snapshot::inspect(&safety).unwrap();
        db.restore(&safety, &newer, &root.join("again.db")).unwrap();
        assert_eq!(db.search(&Default::default()).unwrap().expense, 300);
        drop(db);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn wal_snapshot_is_independent_and_never_overwrites() {
        let p = temp();
        let out = temp();
        let mut db = Ledger::open(&p).unwrap();
        let e = Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            day: "2026-01-02".into(),
            category: "餐饮".into(),
            fen: 999,
            note: "午饭".into(),
        };
        db.save("a", &e).unwrap();
        let info = db.snapshot(&out).unwrap();
        assert_eq!((info.count, info.revision), (1, 1));
        db.save("b", &e).unwrap();
        assert!(db.snapshot(&out).is_err());
        assert_eq!(Snapshot::inspect(&out).unwrap(), info);
        assert_eq!(db.revision().unwrap(), 2);
        drop(db);
        for sql in [
            "PRAGMA user_version=99",
            "PRAGMA user_version=3;DROP INDEX recent_entries",
        ] {
            Connection::open(&out).unwrap().execute_batch(sql).unwrap();
            assert!(Snapshot::inspect(&out).is_err())
        }
        fs::write(&out, b"not sqlite").unwrap();
        assert!(Snapshot::inspect(&out).is_err());
        assert_eq!(fs::read(&out).unwrap(), b"not sqlite");
        for path in [out, p] {
            fs::remove_file(path).unwrap()
        }
    }
}
