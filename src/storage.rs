//! Initial manual-entry schema. Never initialize an existing unknown file.
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use std::{path::Path, time::Duration};
type Result<T> = std::result::Result<T, String>;
pub const EXPENSE: &[&str] = &[
    "餐饮",
    "交通",
    "购物",
    "居住",
    "娱乐",
    "医疗",
    "其他",
    "未分类",
];
pub const INCOME: &[&str] = &["工资", "其他", "未分类"];

pub struct Ledger(Connection);
impl Ledger {
    pub fn open(path: &Path) -> Result<Self> {
        let fresh = match std::fs::File::create_new(path) {
            Ok(_) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(e) => return Err(e.to_string()),
        };
        Self::connect(path, fresh).map_err(|e| e.to_string())
    }
    fn connect(path: &Path, fresh: bool) -> rusqlite::Result<Self> {
        let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.busy_timeout(Duration::from_secs(3))?;
        db.execute_batch("PRAGMA foreign_keys=ON;")?;
        if fresh {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(include_str!("../migrations/0001_init.sql"))?;
            for (kind, names) in [("expense", EXPENSE), ("income", INCOME)] {
                for name in names {
                    tx.execute("INSERT INTO categories(id,direction,name,normalized_name) VALUES(lower(hex(randomblob(16))),?1,?2,?2)",params![kind,name])?;
                }
            }
            tx.commit()?;
        }
        let number = |sql| db.query_row(sql, [], |r| r.get::<_, i64>(0));
        if number("PRAGMA application_id")? != 1163415635
            || number("PRAGMA user_version")? != 1
            || number("SELECT revision FROM ledger_meta WHERE singleton=1 AND currency='CNY'")? < 0
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        if mode != "wal" {
            return Err(rusqlite::Error::InvalidQuery);
        }
        db.execute_batch("PRAGMA synchronous=FULL;")?;
        Ok(Self(db))
    }
    pub fn revision(&self) -> rusqlite::Result<i64> {
        self.0.query_row(
            "SELECT revision FROM ledger_meta WHERE singleton=1",
            [],
            |r| r.get(0),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn temp() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "expenses-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
    #[test]
    fn init_and_reopen() {
        let p = temp();
        for _ in 0..2 {
            let db = Ledger::open(&p).unwrap();
            assert_eq!(db.revision().unwrap(), 0);
            assert_eq!(
                db.0.query_row("SELECT count(*) FROM categories", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                (EXPENSE.len() + INCOME.len()) as i64
            );
        }
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn refuse_unknown_file() {
        let p = temp();
        std::fs::write(&p, b"not an expenses ledger").unwrap();
        assert!(Ledger::open(&p).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"not an expenses ledger");
        std::fs::remove_file(p).unwrap();
    }
}
