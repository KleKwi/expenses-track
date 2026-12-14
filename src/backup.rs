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
fn schema(db: &Connection) -> rusqlite::Result<Vec<(String, String, String, String)>> {
    db.prepare("SELECT type,name,tbl_name,coalesce(sql,'') FROM sqlite_schema ORDER BY type,name")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect()
}
fn validate(db: &Connection) -> rusqlite::Result<Snapshot> {
    let expected = Connection::open_in_memory()?;
    expected.execute_batch(include_str!("../migrations/0001_init.sql"))?;
    expected.execute_batch(IMPORT_SCHEMA)?;
    expected.execute_batch(META)?;
    let number = |sql| db.query_row(sql, [], |r| r.get::<_, i64>(0));
    if number("PRAGMA application_id")? != 1163415635
        || number("PRAGMA user_version")? != 2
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
impl Ledger {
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
    fn wal_snapshot_is_independent_and_never_overwrites() {
        let p = temp();
        let out = temp();
        let mut db = Ledger::open(&p).unwrap();
        let e = Entry {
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
            "PRAGMA user_version=2;DROP INDEX recent_entries",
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
