use super::{Connection, Ledger, Result, TransactionBehavior, Worker, params};
use std::sync::mpsc::Receiver;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub id: String,
    pub income: bool,
    pub name: String,
    pub active: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Catalog {
    pub revision: i64,
    pub items: Vec<Category>,
}
pub enum CategoryChange {
    Add { income: bool, name: String },
    Rename { id: String, name: String },
    SetActive { id: String, active: bool },
}
pub(super) fn read(db: &Connection) -> rusqlite::Result<Catalog> {
    let revision = db.query_row("SELECT revision FROM ledger_meta", [], |r| r.get(0))?;
    let items = db
        .prepare(
            "SELECT id,direction='income',name,active FROM categories ORDER BY direction,rowid",
        )?
        .query_map([], |r| {
            Ok(Category {
                id: r.get(0)?,
                income: r.get(1)?,
                name: r.get(2)?,
                active: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Catalog { revision, items })
}
fn name(raw: &str) -> Result<&str> {
    let s = raw.trim();
    if s.is_empty() || s.chars().any(char::is_control) {
        return Err("分类名称不能为空或包含控制字符".into());
    }
    Ok(s)
}
impl Ledger {
    fn catalog(&self) -> Result<Catalog> {
        let tx = self.0.unchecked_transaction().map_err(|e| e.to_string())?;
        read(&tx).map_err(|e| e.to_string())
    }
    fn change_category(&mut self, revision: i64, change: CategoryChange) -> Result<Catalog> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        if tx
            .execute(
                "UPDATE ledger_meta SET revision=revision+1 WHERE singleton=1 AND revision=?1",
                [revision],
            )
            .map_err(|e| e.to_string())?
            != 1
        {
            return Err("账本已变化，请刷新分类".into());
        }
        let changed=match change{
 CategoryChange::Add{income,name:raw}=>tx.execute("INSERT INTO categories(id,direction,name,normalized_name) VALUES(lower(hex(randomblob(16))),?1,?2,?2)",params![if income{"income"}else{"expense"},name(&raw)?]),
 CategoryChange::Rename{id,name:raw}=>tx.execute("UPDATE categories SET name=?2,normalized_name=?2 WHERE id=?1 AND name<>'未分类' AND name<>?2",params![id,name(&raw)?]),
 CategoryChange::SetActive{id,active}=>tx.execute("UPDATE categories SET active=?2 WHERE id=?1 AND name<>'未分类' AND active<>?2",params![id,active]),
 }.map_err(|e|match e{rusqlite::Error::SqliteFailure(code,_) if code.extended_code.get()==rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE=>"同方向已有此名称（含停用分类）".to_owned(),_=>e.to_string()})?;
        if changed != 1 {
            return Err("分类不存在、未变化或为保留的未分类项".into());
        }
        let result = read(&tx).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(result)
    }
}
impl Worker {
    pub fn catalog(&self) -> Result<Receiver<Result<Catalog>>> {
        self.with_ledger(|db| db.catalog())
    }
    pub fn change_category(
        &self,
        revision: i64,
        change: CategoryChange,
    ) -> Result<Receiver<Result<Catalog>>> {
        self.with_ledger(move |db| db.change_category(revision, change))
    }
}
#[cfg(test)]
mod tests {
    use super::{CategoryChange::*, *};
    use crate::storage::{Entry, Filter, tests::temp};
    #[test]
    fn category_lifecycle_keeps_history() {
        let p = temp();
        let mut db = Ledger::open(&p).unwrap();
        let add = |income, name: &str| Add {
            income,
            name: name.into(),
        };
        let c = db.change_category(0, add(false, " 宠物 ")).unwrap();
        let id = c
            .items
            .iter()
            .find(|c| c.name == "宠物")
            .unwrap()
            .id
            .clone();
        assert!(db.change_category(0, add(true, "宠物")).is_err());
        assert!(db.change_category(1, add(false, "宠物")).is_err());
        assert!(db.change_category(1, add(false, "　")).is_err());
        db.change_category(1, add(true, "宠物")).unwrap();
        let mut e = Entry {
            merchant: None,
            occurred_time: None,
            day: "2026-01-01".into(),
            income: false,
            category: "宠物".into(),
            fen: 123,
            note: String::new(),
        };
        db.save("one", &e).unwrap();
        db.change_category(
            3,
            Rename {
                id: id.clone(),
                name: " 猫粮 ".into(),
            },
        )
        .unwrap();
        let toggle = |active| SetActive {
            id: id.clone(),
            active,
        };
        db.change_category(4, toggle(false)).unwrap();
        let row = db.search(&Filter::default()).unwrap().rows.remove(0);
        assert_eq!(row.category, "猫粮");
        e.category = "猫粮".into();
        assert!(db.save("two", &e).is_err());
        e.note = "保留原分类".into();
        db.modify(&row, Some(&e)).unwrap();
        let rows = db.recent().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].entry, e);
        drop(db);
        let mut db = Ledger::open(&p).unwrap();
        let c = db.catalog().unwrap();
        assert_eq!(c.revision, 6);
        assert!(!c.items.iter().find(|c| c.id == id).unwrap().active);
        db.change_category(6, toggle(true)).unwrap();
        db.save("two", &e).unwrap();
        drop(db);
        std::fs::remove_file(p).unwrap();
    }
}
