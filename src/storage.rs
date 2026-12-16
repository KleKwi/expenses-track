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

const IMPORT_SCHEMA: &str = include_str!("../migrations/0002_import.sql");
const EVENT_SCHEMA: &str = include_str!("../migrations/0003_events.sql");
const IDS_SCHEMA: &str = include_str!("../migrations/0008_bill_ids.sql");
const SOURCE_CATEGORY_SCHEMA: &str = include_str!("../migrations/0009_source_category.sql");
const DETAILS_SCHEMA: &str = include_str!("../migrations/0007_details.sql");
const FORMAT_SCHEMA: &str = include_str!("../migrations/0006_statement_format.sql");
const DIGEST_SCHEMA: &str = include_str!("../migrations/0005_digest.sql");
#[test]
fn digest_upgrade_preserves_legacy_batches() {
    let db = Connection::open_in_memory().unwrap();
    for sql in [
        include_str!("../migrations/0001_init.sql"),
        IMPORT_SCHEMA,
        EVENT_SCHEMA,
        IMPORT_EVENTS,
    ] {
        db.execute_batch(sql).unwrap();
    }
    db.execute_batch("INSERT INTO import_batches(id,template,base_revision) VALUES('a','ledger-v1',0),('b','ledger-v1',1)").unwrap();
    db.execute_batch(DIGEST_SCHEMA).unwrap();
    db.execute_batch(FORMAT_SCHEMA).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM import_batches WHERE statement_format IS NULL",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert!(
        db.execute("UPDATE import_batches SET statement_format='unknown'", [])
            .is_err()
    );
    assert_eq!(
        db.execute(
            "UPDATE import_batches SET statement_format='wechat' WHERE id='b'",
            []
        )
        .unwrap(),
        1
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM import_batches WHERE file_digest IS NULL",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert!(
        db.execute(
            "UPDATE import_batches SET file_digest=zeroblob(31) WHERE id='a'",
            []
        )
        .is_err()
    );
    db.execute(
        "UPDATE import_batches SET file_digest=zeroblob(32) WHERE id='a'",
        [],
    )
    .unwrap();
    assert!(
        db.execute(
            "UPDATE import_batches SET file_digest=zeroblob(32) WHERE id='b'",
            []
        )
        .is_err()
    );
}
const IMPORT_EVENTS: &str = include_str!("../migrations/0004_import_events.sql");
fn upgrade(db: &mut Connection, path: &Path, version: i64) -> rusqlite::Result<()> {
    let token: String = db.query_row("SELECT lower(hex(randomblob(12)))", [], |r| r.get(0))?;
    let copy = path.with_extension(format!("pre-v3-{token}.sqlite"));
    std::fs::File::create_new(&copy)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    db.backup("main", &copy, None::<fn(rusqlite::backup::Progress)>)?;
    let check = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let revision: i64 = check.query_row(
        "SELECT revision FROM ledger_meta WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    if check.query_row("PRAGMA integrity_check",[],|r|r.get::<_,String>(0))?!="ok"||check.prepare("PRAGMA foreign_key_check")?.exists([])?||!check.query_row("SELECT application_id=1163415635 AND user_version=?1 FROM pragma_application_id,pragma_user_version",[version],|r|r.get::<_,bool>(0))?{return Err(rusqlite::Error::InvalidQuery)}
    drop(check);
    db.execute_batch("PRAGMA foreign_keys=OFF")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.query_row(
        "SELECT revision FROM ledger_meta WHERE singleton=1",
        [],
        |r| r.get::<_, i64>(0),
    )? != revision
        || tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? != version
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    // Do not drop unknown columns, indexes or triggers when rebuilding entries.
    let expected = Connection::open_in_memory()?;
    expected.execute_batch(include_str!("../migrations/0001_init.sql"))?;
    if version >= 2 {
        expected.execute_batch(IMPORT_SCHEMA)?;
    }
    if version >= 3 {
        expected.execute_batch(EVENT_SCHEMA)?;
    }
    if version >= 4 {
        expected.execute_batch(IMPORT_EVENTS)?;
    }
    if version >= 5 {
        expected.execute_batch(DIGEST_SCHEMA)?;
    }
    if version >= 6 {
        expected.execute_batch(FORMAT_SCHEMA)?;
    }
    if version >= 7 {
        expected.execute_batch(DETAILS_SCHEMA)?;
    }
    if version >= 8 {
        expected.execute_batch(IDS_SCHEMA)?;
    }
    if backup::schema(&tx)? != backup::schema(&expected)? {
        return Err(rusqlite::Error::InvalidQuery);
    }
    if version == 1 {
        tx.execute_batch(IMPORT_SCHEMA)?;
    }
    if version < 3 {
        tx.execute_batch(EVENT_SCHEMA)?;
    }
    if version < 4 {
        tx.execute_batch(IMPORT_EVENTS)?;
    }
    if version < 5 {
        tx.execute_batch(DIGEST_SCHEMA)?;
    }
    if version < 6 {
        tx.execute_batch(FORMAT_SCHEMA)?;
    }
    if version < 7 {
        tx.execute_batch(DETAILS_SCHEMA)?;
    }
    if version < 8 {
        tx.execute_batch(IDS_SCHEMA)?;
    }
    tx.execute_batch(SOURCE_CATEGORY_SCHEMA)?;
    if tx.prepare("PRAGMA foreign_key_check")?.exists([])?
        || tx.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok"
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    tx.commit()?;
    db.execute_batch("PRAGMA foreign_keys=ON")
}
#[path = "backup.rs"]
mod backup;
#[path = "batch.rs"]
mod batch;
#[path = "categories.rs"]
mod categories;
pub use backup::Snapshot;
pub use categories::{Catalog, Category, CategoryChange};
#[path = "history.rs"]
mod history;
#[path = "statistics.rs"]
pub mod statistics;
pub use history::{History, ImportOverview};
#[path = "preview.rs"]
mod preview;
#[path = "transfer.rs"]
mod transfer;
pub use batch::{Batch, ImportEvent, Posting, Receipt};
pub use preview::{FilePreview, Item, Preview, Status, Totals};
pub use transfer::decode_export;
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
            tx.execute_batch(IMPORT_SCHEMA)?;
            tx.execute_batch(EVENT_SCHEMA)?;
            tx.execute_batch(IMPORT_EVENTS)?;
            tx.execute_batch(DIGEST_SCHEMA)?;
            tx.execute_batch(FORMAT_SCHEMA)?;
            tx.execute_batch(DETAILS_SCHEMA)?;
            tx.execute_batch(IDS_SCHEMA)?;
            tx.execute_batch(SOURCE_CATEGORY_SCHEMA)?;
            tx.commit()?;
        }
        let number = |sql| db.query_row(sql, [], |r| r.get::<_, i64>(0));
        if number("PRAGMA application_id")? != 1163415635
            || !matches!(number("PRAGMA user_version")?, 1..=9)
            || number("SELECT revision FROM ledger_meta WHERE singleton=1 AND currency='CNY'")? < 0
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let version = number("PRAGMA user_version")?;
        if version < 9 {
            upgrade(&mut db, path, version)?;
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub merchant: Option<String>,
    pub occurred_time: Option<String>,
    pub income: bool,
    pub day: String,
    pub category: String,
    pub fen: i64,
    pub note: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Special {
    Refund(Option<String>),
    Transfer,
}
impl Special {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Refund(_) => "退款",
            Self::Transfer => "内部转账",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub source_label: &'static str,
    pub category_net: Option<i128>,
    pub special: Option<Special>,
    pub id: String,
    pub version: i64,
    pub entry: Entry,
}
impl std::ops::Deref for Row {
    type Target = Entry;
    fn deref(&self) -> &Entry {
        &self.entry
    }
}
#[derive(Clone)]
pub enum Change {
    Purge {
        revision: i64,
        ids: Vec<String>,
    },
    RestoreDeleted {
        revision: i64,
        ids: Vec<String>,
    },
    Bulk {
        revision: i64,
        ids: Vec<String>,
        category_id: Option<String>,
    },
    Create(String, Entry),
    CreateSpecial(String, Entry, Special),
    Replace(Row, Entry),
    Delete(Row),
}
impl Ledger {
    fn apply(&mut self, change: Change) -> std::result::Result<(), Failure> {
        match change {
            Change::Purge { revision, ids } => self.purge(revision, ids),
            Change::Create(id, e) => self.save(&id, &e).map_err(|_| Failure::Write),
            Change::CreateSpecial(id, e, event) => self
                .save_event(&id, &e, Some(&event))
                .map_err(write_failure),
            Change::RestoreDeleted { revision, ids } => self.restore_deleted(revision, ids),
            Change::Replace(row, e) => self.modify(&row, Some(&e)),
            Change::Delete(row) => self.modify(&row, None),
            Change::Bulk {
                revision,
                ids,
                category_id,
            } => self.bulk(revision, ids, category_id),
        }
    }
    fn purge(&mut self, revision: i64, ids: Vec<String>) -> std::result::Result<(), Failure> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(write_failure)?;
        Self::pick_deleted(&tx, revision, &ids)?;
        if tx
            .prepare("SELECT 1 FROM entries WHERE original_id IN picked AND id NOT IN picked")
            .and_then(|mut q| q.exists([]))
            .map_err(write_failure)?
        {
            return Err(Failure::RefundConstraint);
        }
        let count = tx
            .execute(
                "DELETE FROM entries WHERE id IN picked AND deleted_at IS NOT NULL",
                [],
            )
            .map_err(write_failure)?;
        if count != ids.len() {
            return Err(Failure::Conflict);
        }
        tx.execute_batch("DROP TABLE temp.picked; UPDATE ledger_meta SET revision=revision+1")
            .map_err(write_failure)?;
        tx.commit().map_err(write_failure)
    }
    fn restore_deleted(
        &mut self,
        revision: i64,
        ids: Vec<String>,
    ) -> std::result::Result<(), Failure> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(write_failure)?;
        Self::pick_deleted(&tx, revision, &ids)?;
        // Parent purchases must be active before refund triggers check totals and category.
        for linked in [false, true] {
            tx.execute("UPDATE entries SET deleted_at=NULL,version=version+1,updated_at=CURRENT_TIMESTAMP WHERE id IN picked AND (original_id IS NOT NULL)=?1",[linked]).map_err(write_failure)?;
        }
        tx.execute_batch("DROP TABLE temp.picked; UPDATE ledger_meta SET revision=revision+1")
            .map_err(write_failure)?;
        tx.commit().map_err(write_failure)
    }
    fn pick_deleted(
        tx: &rusqlite::Transaction<'_>,
        revision: i64,
        ids: &[String],
    ) -> std::result::Result<(), Failure> {
        if ids.is_empty()
            || tx
                .query_row("SELECT revision FROM ledger_meta", [], |r| {
                    r.get::<_, i64>(0)
                })
                .map_err(write_failure)?
                != revision
        {
            return Err(Failure::Conflict);
        }
        tx.execute_batch("CREATE TEMP TABLE picked(id TEXT PRIMARY KEY)")
            .map_err(write_failure)?;
        let mut add=tx.prepare("INSERT OR IGNORE INTO picked SELECT id FROM entries WHERE id=?1 AND deleted_at IS NOT NULL").map_err(write_failure)?;
        for id in ids {
            if add.execute([id]).map_err(write_failure)? != 1 {
                return Err(Failure::Conflict);
            }
        }
        Ok(())
    }
    fn bulk(
        &mut self,
        revision: i64,
        ids: Vec<String>,
        category: Option<String>,
    ) -> std::result::Result<(), Failure> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(write_failure)?;
        if ids.is_empty()
            || tx
                .query_row("SELECT revision FROM ledger_meta", [], |r| {
                    r.get::<_, i64>(0)
                })
                .map_err(write_failure)?
                != revision
        {
            return Err(Failure::Conflict);
        }
        tx.execute_batch("CREATE TEMP TABLE picked(id TEXT PRIMARY KEY)")
            .map_err(write_failure)?;
        {
            let mut add=tx.prepare("INSERT OR IGNORE INTO picked SELECT id FROM entries WHERE id=?1 AND deleted_at IS NULL").map_err(write_failure)?;
            for id in &ids {
                if add.execute([id]).map_err(write_failure)? != 1 {
                    return Err(Failure::Conflict);
                }
            }
        }
        if let Some(cat) = category.as_ref() {
            let valid:i64=tx.query_row("SELECT count(*) FROM entries e JOIN categories c ON c.direction=e.category_direction WHERE e.id IN picked AND c.active=1 AND c.id=?1 AND e.kind<>'transfer'",[cat],|r|r.get(0)).map_err(write_failure)?;
            if valid != ids.len() as i64 {
                return Err(Failure::Write);
            }
        }
        // Stage only selected refunds inside this transaction. Restoring them rechecks the parent and cumulative limit.
        tx.execute("UPDATE entries SET deleted_at=CURRENT_TIMESTAMP WHERE id IN picked AND original_id IS NOT NULL",[]).map_err(write_failure)?;
        let changed = if let Some(cat) = category {
            tx.execute("UPDATE entries SET category_id=?1,version=version+1,updated_at=CURRENT_TIMESTAMP WHERE id IN picked AND original_id IS NULL",[&cat]).map_err(write_failure)? + tx.execute("UPDATE entries SET category_id=?1,deleted_at=NULL,version=version+1,updated_at=CURRENT_TIMESTAMP WHERE id IN picked AND original_id IS NOT NULL",[&cat]).map_err(write_failure)?
        } else {
            tx.execute("UPDATE entries SET deleted_at=CURRENT_TIMESTAMP,version=version+1,updated_at=CURRENT_TIMESTAMP WHERE id IN picked",[]).map_err(write_failure)?
        };
        if changed != ids.len() {
            return Err(Failure::Conflict);
        }
        tx.execute_batch("DROP TABLE temp.picked; UPDATE ledger_meta SET revision=revision+1")
            .map_err(write_failure)?;
        tx.commit().map_err(write_failure)
    }
    fn modify(
        &mut self,
        row: &Row,
        replacement: Option<&Entry>,
    ) -> std::result::Result<(), Failure> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| Failure::Write)?;
        let changed=if let Some(e)=replacement {
let (kind,_,category)=event_fields(e,row.special.as_ref()).map_err(|_|Failure::Write)?;
            tx.execute("UPDATE entries SET kind=?3, amount_fen=?4, occurred_day=?5, note=?6,merchant=?8,occurred_time=?9,
                category_id=(SELECT id FROM categories WHERE direction=CASE WHEN ?3='income' THEN 'income' ELSE 'expense' END AND name=?7 AND (active=1 OR categories.id=entries.category_id)),
                version=version+1,updated_at=CURRENT_TIMESTAMP
                WHERE id=?1 AND version=?2 AND deleted_at IS NULL",params![row.id,row.version,kind,e.fen,e.day,e.note,category,e.merchant,e.occurred_time])
        }else{
            tx.execute("UPDATE entries SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP,version=version+1
                WHERE id=?1 AND version=?2 AND deleted_at IS NULL",params![row.id,row.version])
        }.map_err(write_failure)?;
        if changed != 1 {
            return Err(Failure::Conflict);
        }
        tx.execute("UPDATE ledger_meta SET revision=revision+1", [])
            .map_err(|_| Failure::Write)?;
        tx.commit().map_err(|_| Failure::Write)
    }
    fn save(&mut self, id: &str, e: &Entry) -> rusqlite::Result<()> {
        self.save_event(id, e, None)
    }
    fn save_event(&mut self, id: &str, e: &Entry, event: Option<&Special>) -> rusqlite::Result<()> {
        use rusqlite::OptionalExtension;
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (kind, original, category) = event_fields(e, event)?;
        let args = params![
            id,
            kind,
            e.fen,
            e.day,
            category,
            e.note,
            original,
            e.merchant,
            e.occurred_time
        ];
        let same=tx.query_row("SELECT kind=?2 AND amount_fen=?3 AND occurred_day=?4 AND name IS ?5 AND note=?6 AND original_id IS ?7 AND merchant IS ?8 AND occurred_time IS ?9 FROM operations o JOIN entries e ON e.id=o.result_id LEFT JOIN categories c ON c.id=e.category_id WHERE operation_id=?1",args,|r|r.get::<_,bool>(0)).optional()?;
        match same {
            Some(true) => return Ok(()),
            Some(false) => return Err(rusqlite::Error::InvalidQuery),
            None => {}
        }
        tx.execute("INSERT INTO entries(id,kind,amount_fen,occurred_day,category_id,note,original_id,merchant,occurred_time) VALUES(?1,?2,?3,?4,(SELECT id FROM categories WHERE direction=CASE WHEN ?2='income' THEN 'income' ELSE 'expense' END AND name=?5 AND active=1),?6,?7,?8,?9)",args)?;
        tx.execute(
            "INSERT INTO operations(operation_id,result_id) VALUES(?1,?1)",
            [id],
        )?;
        tx.execute("UPDATE ledger_meta SET revision=revision+1", [])?;
        tx.commit()
    }
    #[cfg(test)]
    fn recent(&self) -> rusqlite::Result<Vec<Row>> {
        Ok(self.search(&Filter::default())?.rows)
    }
    fn search(&self, f: &Filter) -> rusqlite::Result<Matches> {
        let tx = self.0.unchecked_transaction()?;
        let mut monthly;
        let catalog = categories::read(&tx)?;
        let mut result = Matches {
            revision: catalog.revision,
            catalog,
            ..Default::default()
        };
        // The recycle bin always spans the ledger, independent of the current filters.
        if f.month_offset.is_none() {
            let mut q=tx.prepare("SELECT e.id,occurred_day,coalesce(datetime(deleted_at,'localtime'),deleted_at),kind,amount_fen,coalesce(name,''),trim(coalesce(merchant,'')||' '||note) FROM entries e LEFT JOIN categories c ON c.id=e.category_id WHERE deleted_at IS NOT NULL ORDER BY deleted_at DESC,e.id DESC")?;
            result.deleted = q
                .query_map([], |r| {
                    Ok(DeletedBill {
                        id: r.get(0)?,
                        day: r.get(1)?,
                        deleted: r.get(2)?,
                        kind: r.get(3)?,
                        fen: r.get(4)?,
                        category: r.get(5)?,
                        description: r.get(6)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
        }
        let f = if let Some(offset) = f.month_offset {
            let (start, end, today) = month_snapshot(&tx, offset)?;
            result.as_of = Some(today);
            result.range = Some((start.clone(), end.clone()));
            monthly = Filter::default();
            monthly.start = Some(start);
            monthly.end = Some(end);
            &monthly
        } else {
            f
        };
        let base = FILTER_BASE;
        let args = params![
            f.start.as_deref().unwrap_or("0001-01-01"),
            f.end.as_deref().unwrap_or("9999-12-31"),
            f.kind_code(),
            f.category,
            f.keyword,
            f.imported,
            f.statement_format.map(|s| s.code()),
            f.merchant.as_deref()
        ];
        {
            let mut totals = tx.prepare(&format!(
                "SELECT kind,amount_fen,coalesce(name,''),occurred_day,e.origin,(SELECT ib.statement_format FROM import_rows ir JOIN import_batches ib ON ib.id=ir.batch_id WHERE ir.entry_id=e.id),e.id {base} ORDER BY occurred_day DESC,e.occurred_time DESC,e.id DESC"
            ))?;
            let mut cursor = totals.query(args)?;
            while let Some(row) = cursor.next()? {
                if f.month_offset.is_none() && result.range.is_none() {
                    let kind = row.get::<_, String>(0)?;
                    result.ordered_amounts.push((row.get(6)?, row.get(1)?));
                    result.targets.insert(
                        row.get(6)?,
                        (kind != "transfer").then_some(kind == "income"),
                    );
                }
                let label = match row.get::<_, String>(4)?.as_str() {
                    "manual" => "非导入",
                    "import" => match row.get::<_, Option<String>>(5)?.as_deref() {
                        Some("wechat") => "微信支付",
                        Some("alipay") => "支付宝",
                        Some("ledger-v1" | "export-v1" | "export-v2") => "模板与回导",
                        _ => "未知格式",
                    },
                    _ => "未知来源",
                };
                *result.source_counts.entry(label).or_default() += 1;
                result.record(
                    &row.get::<_, String>(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                )?;
            }
        }
        result.page = f.page.min(result.pages() - 1);
        {
            let offset = result.page * PAGE_SIZE;
            let mut q=tx.prepare(&format!("SELECT kind='income',occurred_day,coalesce(name,''),amount_fen,note,e.id,e.version,kind,original_id,e.merchant,e.occurred_time,e.origin,(SELECT ib.statement_format FROM import_rows ir JOIN import_batches ib ON ib.id=ir.batch_id WHERE ir.entry_id=e.id) {base} ORDER BY occurred_day DESC,e.occurred_time DESC,e.id DESC LIMIT {PAGE_SIZE} OFFSET {offset}"))?;
            result.rows = q
                .query_map(args, |r| {
                    let source_label = match r.get::<_, String>(11)?.as_str() {
                        "manual" => "非导入",
                        "import" => match r.get::<_, Option<String>>(12)?.as_deref() {
                            Some("wechat") => "微信支付",
                            Some("alipay") => "支付宝",
                            Some("ledger-v1") => "账本流水 V1",
                            Some("export-v1") => "回导 V1",
                            Some("export-v2") => "回导 V2",
                            _ => "文件导入 · 格式未知",
                        },
                        _ => "未知",
                    };
                    let category_net = match r.get::<_, String>(7)?.as_str() {
                        "expense" | "refund" => {
                            result.categories.get(&r.get::<_, String>(2)?).copied()
                        }
                        _ => None,
                    };
                    Ok(Row {
                        source_label,
                        category_net,
                        special: match r.get::<_, String>(7)?.as_str() {
                            "refund" => Some(Special::Refund(r.get(8)?)),
                            "transfer" => Some(Special::Transfer),
                            _ => None,
                        },
                        id: r.get(5)?,
                        version: r.get(6)?,
                        entry: Entry {
                            merchant: r.get(9)?,
                            occurred_time: r.get(10)?,
                            income: r.get(0)?,
                            day: r.get(1)?,
                            category: r.get(2)?,
                            fen: r.get(3)?,
                            note: r.get(4)?,
                        },
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
        }
        tx.commit()?;
        Ok(result)
    }
}
fn event_fields<'a>(
    e: &'a Entry,
    event: Option<&'a Special>,
) -> rusqlite::Result<(&'static str, Option<&'a str>, Option<&'a str>)> {
    if e.income && event.is_some() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(match event {
        Some(Special::Transfer) => ("transfer", None, None),
        Some(Special::Refund(id)) => ("refund", id.as_deref(), Some(e.category.as_str())),
        None => (
            if e.income { "income" } else { "expense" },
            None,
            Some(e.category.as_str()),
        ),
    })
}
const FILTER_BASE: &str =
    "FROM entries e LEFT JOIN categories c ON c.id=e.category_id WHERE deleted_at IS NULL
AND occurred_day BETWEEN ?1 AND ?2 AND (?3 IS NULL OR (?3=1 AND kind='income') OR (?3=0 AND kind IN ('expense','refund')) OR (?3=2 AND kind='expense') OR (?3=3 AND kind='refund') OR (?3=4 AND kind='transfer'))
AND (?4 IS NULL OR name=?4) AND (instr(lower(note),lower(?5))>0 OR instr(lower(e.merchant),lower(?5))>0) AND (?6 IS NULL OR (e.origin='import')=?6)
AND (?7 IS NULL OR EXISTS(SELECT 1 FROM import_rows ir JOIN import_batches ib ON ib.id=ir.batch_id WHERE ir.entry_id=e.id AND ib.statement_format=?7))
 AND (?8 IS NULL OR trim(coalesce((SELECT o.merchant FROM entries o WHERE o.id=e.original_id),e.merchant,''))=?8)";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExactKind {
    Expense = 2,
    Refund = 3,
    Transfer = 4,
}
impl Filter {
    fn kind_code(&self) -> Option<i32> {
        self.exact_kind
            .map(|k| k as i32)
            .or_else(|| self.income.map(i32::from))
    }
}
const PAGE_SIZE: usize = 30;
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub month_offset: Option<i32>,
    pub start: Option<String>,
    pub end: Option<String>,
    pub income: Option<bool>,
    pub exact_kind: Option<ExactKind>,
    pub category: Option<String>,
    /// Exact attributed merchant; empty selects the unnamed group.
    pub merchant: Option<String>,
    pub keyword: String,
    pub imported: Option<bool>,
    pub statement_format: Option<crate::import::StatementFormat>,
    pub page: usize,
}
#[derive(Debug)]
pub struct DeletedBill {
    pub id: String,
    pub day: String,
    pub deleted: String,
    pub kind: String,
    pub fen: i64,
    pub category: String,
    pub description: String,
}
#[derive(Default, Debug)]
pub struct Matches {
    pub deleted: Vec<DeletedBill>,
    /// All matching IDs at this revision, not just the visible page.
    pub ordered_amounts: Vec<(String, i64)>,
    pub targets: std::collections::BTreeMap<String, Option<bool>>,
    pub catalog: Catalog,
    pub revision: i64,
    pub source_counts: std::collections::BTreeMap<&'static str, usize>,
    pub category_counts: std::collections::BTreeMap<String, usize>,
    pub range: Option<(String, String)>,
    as_of: Option<String>,
    pub categories: std::collections::BTreeMap<String, i128>,
    pub daily: std::collections::BTreeMap<String, i128>,
    pub daily_income: std::collections::BTreeMap<String, i128>,
    pub rows: Vec<Row>,
    pub count: usize,
    pub page: usize,
    pub income: i128,
    /// Net of refunds, in fen.
    pub expense: i128,
    pub gross_expense: i128,
    pub refunds: i128,
    pub transfers: i128,
    pub income_count: usize,
    pub purchases: usize,
    pub refund_count: usize,
}
fn month_range(tx: &Connection, offset: i32) -> rusqlite::Result<(String, String)> {
    month_snapshot(tx, offset).map(|(a, b, _)| (a, b))
}
fn month_snapshot(tx: &Connection, offset: i32) -> rusqlite::Result<(String, String, String)> {
    tx.query_row("SELECT date('now','localtime','start of month',?1),date('now','localtime','start of month',?1,'+1 month','-1 day'),date('now','localtime')",[format!("{offset} months")],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
}
#[test]
fn net_expense_by_event_month() {
    let mut m = Matches::default();
    for (kind, amount, category) in [
        ("income", 500000, "工资"),
        ("transfer", 100000, ""),
        ("expense", 10000, "餐饮"),
        ("refund", 3000, "餐饮"),
        ("expense", 3000, "交通"),
    ] {
        m.record(kind, amount, category.into(), "2026-11-01".into())
            .unwrap();
    }
    assert_eq!(
        (m.income, m.expense, m.income - m.expense),
        (500000, 10000, 490000)
    );
    assert_eq!((m.purchases, m.refund_count, m.transfers), (2, 1, 100000));
    assert_eq!(m.daily.values().sum::<i128>(), m.expense);
    assert_eq!(m.categories.values().sum::<i128>(), m.expense);
    assert_eq!(crate::question::breakdown(&m, None)[0].tenths, Some(700));
    let mut next = Matches::default();
    next.record("refund", 2000, "餐饮".into(), "2026-12-01".into())
        .unwrap();
    assert_eq!((m.income_count, next.income_count), (1, 0));
    assert_eq!(m.daily_income["2026-11-01"], 500000);
    assert!(next.daily_income.is_empty());
    assert_eq!(next.daily["2026-12-01"], -2000);
    assert_eq!((next.expense, next.income, next.purchases), (-2000, 0, 0));
    let rows = crate::question::breakdown(&next, None);
    assert_eq!((rows[0].tenths, rows[0].count), (None, 0));
}
#[test]
fn elapsed_average_excludes_future_and_rounds_signed_cents() {
    let mut m = Matches {
        range: Some(("2024-02-01".into(), "2024-02-29".into())),
        ..Default::default()
    };
    for (day, kind, fen) in [
        (1, "expense", 101),
        (2, "transfer", 10000),
        (3, "refund", 203),
        (29, "expense", 392),
    ] {
        m.record(kind, fen, String::new(), format!("2024-02-{day:02}"))
            .unwrap();
    }
    for (date, want) in [
        ("2024-01-31", None),
        ("2024-02-02", Some((51, 2))),
        ("2024-02-04", Some((-26, 4))),
        ("2024-03-01", Some((10, 29))),
    ] {
        m.as_of = Some(date.into());
        assert_eq!(m.daily_average(), want);
    }
}
impl Matches {
    /// Inclusive local calendar days, including zero-spend days; half cents round away from zero.
    pub fn daily_average(&self) -> Option<(i128, i128)> {
        let (start, end) = self.range.as_ref()?;
        let until = self.as_of.as_ref()?.min(end);
        if until < start {
            return None;
        }
        let days = until
            .get(8..)?
            .parse::<i128>()
            .ok()
            .filter(|d| (1..=31).contains(d))?;
        let net: i128 = self
            .daily
            .iter()
            .filter(|(day, _)| *day >= start && *day <= until)
            .map(|(_, v)| *v)
            .sum();
        Some(((net + net.signum() * (days / 2)) / days, days))
    }

    fn record(
        &mut self,
        kind: &str,
        amount: i64,
        category: String,
        day: String,
    ) -> rusqlite::Result<()> {
        let fen = i128::from(amount);
        match kind {
            "income" => {
                self.income += fen;
                self.income_count += 1;
                *self.daily_income.entry(day).or_default() += fen;
            }
            "transfer" => self.transfers += fen,
            "expense" | "refund" => {
                let count = self.category_counts.entry(category.clone()).or_default();
                let net = if kind == "expense" {
                    self.purchases += 1;
                    self.gross_expense += fen;
                    *count += 1;
                    fen
                } else {
                    self.refund_count += 1;
                    self.refunds += fen;
                    -fen
                };
                self.expense += net;
                *self.categories.entry(category).or_default() += net;
                *self.daily.entry(day).or_default() += net;
            }
            _ => return Err(rusqlite::Error::InvalidQuery),
        }
        self.count += 1;
        Ok(())
    }
    pub fn pages(&self) -> usize {
        self.count.div_ceil(PAGE_SIZE).max(1)
    }
}
use std::sync::mpsc::{self, Receiver, SyncSender};
#[derive(Debug)]
pub enum Failure {
    Unavailable(String),
    Write,
    RefundConstraint,
    Conflict,
    Refresh,
}
fn write_failure(error: rusqlite::Error) -> Failure {
    match error {
        rusqlite::Error::SqliteFailure(_, Some(msg))
            if matches!(
                msg.as_str(),
                "退款须关联有效的同分类支出且累计不超过原金额" | "请先处理关联退款"
            ) =>
        {
            Failure::RefundConstraint
        }
        _ => Failure::Write,
    }
}
type Response = std::result::Result<Matches, Failure>;
pub type Reply = Receiver<Response>;
type Request = Box<dyn FnOnce(&mut Result<Ledger>) + Send>;
pub struct Worker(SyncSender<Request>, std::thread::JoinHandle<()>);
impl Worker {
    pub fn start(path: std::path::PathBuf) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Request>(8);
        let join = std::thread::Builder::new()
            .name("ledger".into())
            .spawn(move || {
                // Hold the sidecar handle for the connection lifetime. A crash releases the OS lock.
                let guard = (|| -> Result<std::fs::File> {
                    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                        std::fs::create_dir_all(parent).map_err(|err|format!("无法创建账本目录：{}。{}。可通过 EXPENSES_DATA_DIR 指定可写的绝对目录。",parent.display(),err))?;
                    }
                    let lock = std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .create(true)
                        .truncate(false)
                        .open(path.with_extension("lock"))
                        .map_err(|_| "无法打开账本锁文件")?;
                    lock.try_lock()
                        .map_err(|_| "账本已被占用或无法加锁，请检查其他窗口")?;
                    Ok(lock)
                })();
                let mut db = guard.as_ref().map_err(Clone::clone).and_then(|_| {
                    Ledger::open(&path)
                        .map_err(|_| "账本无法打开，请检查文件、版本或权限".to_owned())
                });
                for request in rx { request(&mut db); }
            })?;
        Ok(Self(tx, join))
    }
    /// Drain accepted requests and close SQLite. Call off the UI thread.
    pub fn shutdown(self) -> std::thread::Result<()> {
        drop(self.0);
        self.1.join()
    }
    pub fn request(&self, write: Option<Change>) -> Result<Reply> {
        self.query(write, Filter::default())
    }
    pub fn query(&self, write: Option<Change>, filter: Filter) -> Result<Reply> {
        self.enqueue(move |db| {
            let db = db.as_mut().map_err(|e| Failure::Unavailable(e.clone()))?;
            if let Some(change) = write {
                db.apply(change)?;
            }
            db.search(&filter).map_err(|_| Failure::Refresh)
        })
    }
    pub fn snapshot(&self, path: std::path::PathBuf) -> Result<Receiver<Result<Snapshot>>> {
        self.with_ledger(move |db| db.snapshot(&path))
    }
    pub fn inspect_restore(
        &self,
        path: std::path::PathBuf,
    ) -> Result<Receiver<Result<(Snapshot, i64)>>> {
        self.with_ledger(move |db| {
            Ok((
                Snapshot::inspect(&path)?,
                db.revision().map_err(|e| e.to_string())?,
            ))
        })
    }
    pub fn restore(
        &self,
        path: std::path::PathBuf,
        confirmed: Snapshot,
        revision: i64,
        safety: std::path::PathBuf,
    ) -> Result<Receiver<Result<()>>> {
        self.with_ledger(move |db| {
            if db.revision().map_err(|e| e.to_string())? != revision {
                return Err("当前账本已变化，请重新核对备份".into());
            }
            db.restore(&path, &confirmed, &safety)
        })
    }
    pub fn post_batch(&self, batch: Batch) -> Result<Receiver<Result<Receipt>>> {
        self.with_ledger(move |db| db.post_batch(&batch))
    }
    pub fn batch_rows(&self, id: String) -> Result<Receiver<Result<Vec<Posting>>>> {
        self.with_ledger(move |db| db.batch_rows(&id))
    }
    fn with_ledger<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Ledger) -> Result<T> + Send + 'static,
    ) -> Result<Receiver<Result<T>>> {
        self.enqueue(move |db| db.as_mut().map_err(|e| e.clone()).and_then(job))
    }
    fn enqueue<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Result<Ledger>) -> T + Send + 'static,
    ) -> Result<Receiver<T>> {
        let (tx, rx) = mpsc::channel();
        self.0
            .try_send(Box::new(move |db| {
                let _ = tx.send(job(db));
            }))
            .map_err(|e| e.to_string())?;
        Ok(rx)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn temp() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT_DB: AtomicUsize = AtomicUsize::new(0);
        std::env::temp_dir().join(format!(
            "expenses-{}-{}-{}.db",
            NEXT_DB.fetch_add(1, Ordering::Relaxed),
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
    #[test]
    fn persist_retry_and_rollback() {
        let p = temp();
        let e = Entry {
            merchant: Some("面馆".into()),
            occurred_time: Some("12:05:30".into()),
            income: false,
            day: "2024-02-29".into(),
            category: "餐饮".into(),
            fen: 29,
            note: "午餐 🍜".into(),
        };
        {
            let mut db = Ledger::open(&p).unwrap();
            db.save("a", &e).unwrap();
            db.save("a", &e).unwrap();
            let mut bad = e.clone();
            bad.merchant = None;
            assert!(db.save("a", &bad).is_err());
            bad = e.clone();
            bad.occurred_time = None;
            assert!(db.save("a", &bad).is_err());
            bad = e.clone();
            bad.fen = 30;
            assert!(db.save("a", &bad).is_err());
            bad.day = "2023-02-29".into();
            assert!(db.save("b", &bad).is_err());
            assert!(db.save(" ", &e).is_err());
            assert_eq!(db.revision().unwrap(), 1);
        }
        let worker = Worker::start(p.clone()).unwrap();
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().rows,
            vec![Row {
                source_label: "非导入",
                category_net: Some(e.fen.into()),
                special: None,
                id: "a".into(),
                version: 1,
                entry: e
            }]
        );
        worker.shutdown().unwrap();
        std::fs::remove_file(p.with_extension("lock")).unwrap();
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn worker_excludes_other_instances_and_reopens() {
        let p = temp();
        let first = Worker::start(p.clone()).unwrap();
        let entry = Entry {
            merchant: None,
            occurred_time: None,
            income: true,
            day: "2026-12-13".into(),
            category: "工资".into(),
            fen: 1234,
            note: "测试".into(),
        };
        let write = Some(Change::Create("test-1".to_owned(), entry.clone()));
        for _ in 0..2 {
            assert_eq!(
                first
                    .request(write.clone())
                    .unwrap()
                    .recv()
                    .unwrap()
                    .unwrap()
                    .rows,
                vec![Row {
                    source_label: "非导入",
                    category_net: None,
                    special: None,
                    id: "test-1".into(),
                    version: 1,
                    entry: entry.clone()
                }]
            );
        }
        let mut invalid = entry.clone();
        invalid.day = "2026-02-30".into();
        assert!(matches!(
            first
                .request(Some(Change::Create("bad".into(), invalid)))
                .unwrap()
                .recv()
                .unwrap(),
            Err(Failure::Write)
        ));
        let second = Worker::start(p.clone()).unwrap();
        assert!(second.request(None).unwrap().recv().unwrap().is_err());
        second.shutdown().unwrap();
        first.shutdown().unwrap();
        let reopened = Worker::start(p.clone()).unwrap();
        assert_eq!(
            reopened
                .request(None)
                .unwrap()
                .recv()
                .unwrap()
                .unwrap()
                .rows,
            vec![Row {
                source_label: "非导入",
                category_net: None,
                special: None,
                id: "test-1".into(),
                version: 1,
                entry
            }]
        );
        reopened.shutdown().unwrap();
        std::fs::remove_file(p.with_extension("lock")).unwrap();
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    #[ignore = "manual NFR-01 worker latency, excludes rendering"]
    fn worker_p95_10k() {
        use std::time::{Duration, Instant};
        let p = temp();
        drop(Ledger::open(&p).unwrap());
        let conn = rusqlite::Connection::open(&p).unwrap();
        let current = month_range(&conn, 0).unwrap().0;
        let previous = month_range(&conn, -1).unwrap().0;
        let inserted = conn
            .execute(
                "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<10000)
            INSERT INTO entries(id,kind,amount_fen,occurred_day,category_id,note)
            SELECT printf('sample-%d',n),'expense',100,CASE WHEN n%2=0 THEN ?1 ELSE ?2 END,
            (SELECT id FROM categories WHERE name='餐饮' AND direction='expense'),
            CASE WHEN n%4<2 THEN '午餐' ELSE '晚餐' END FROM seq",
                rusqlite::params![current, previous],
            )
            .unwrap();
        assert_eq!(inserted, 10000);
        drop(conn);
        let worker = Worker::start(p.clone()).unwrap();
        let mut results = Vec::new();
        for mode in ["month", "keyword"] {
            let mut samples = Vec::new();
            for i in 0..32 {
                let mut f = Filter::default();
                if mode == "month" {
                    f.month_offset = Some(-(i % 2));
                } else {
                    f.keyword = if i % 2 == 0 { "午餐" } else { "晚餐" }.into();
                }
                let start = Instant::now();
                let m = worker.query(None, f).unwrap().recv().unwrap().unwrap();
                let elapsed = start.elapsed();
                assert_eq!((m.count, m.expense), (5000, 500000));
                if i >= 2 {
                    samples.push(elapsed);
                }
            }
            samples.sort_unstable();
            // Nearest rank: ceil(30 * 0.95) = 29.
            println!("{mode} n=30 p95={:?} max={:?}", samples[28], samples[29]);
            results.push(samples[28]);
        }
        worker.shutdown().unwrap();
        std::fs::remove_file(p.with_extension("lock")).unwrap();
        std::fs::remove_file(p).unwrap();
        assert!(results.iter().all(|&d| d <= Duration::from_millis(500)));
    }
    #[test]
    fn bulk_changes_are_atomic_and_revision_bound() {
        let p = temp();
        let mut db = Ledger::open(&p).unwrap();
        let e = Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            day: "2026-12-01".into(),
            category: "餐饮".into(),
            fen: 1200,
            note: String::new(),
        };
        db.save("parent", &e).unwrap();
        db.save("other", &e).unwrap();
        db.save_event("refund", &e, Some(&Special::Refund(Some("parent".into()))))
            .unwrap();
        let m = db.search(&Filter::default()).unwrap();
        let rev = m.revision;
        let cat = m
            .catalog
            .items
            .iter()
            .find(|c| c.name == "交通")
            .unwrap()
            .id
            .clone();
        let all = m.targets.keys().cloned().collect::<Vec<_>>();
        assert!(matches!(
            db.bulk(rev, vec!["other".into(), "parent".into()], None),
            Err(Failure::RefundConstraint)
        ));
        assert!(
            db.bulk(rev, vec!["refund".into()], Some(cat.clone()))
                .is_err()
        );
        assert_eq!(db.search(&Filter::default()).unwrap().rows, m.rows);
        db.bulk(rev, all.clone(), Some(cat)).unwrap();
        assert!(
            db.search(&Filter::default())
                .unwrap()
                .rows
                .iter()
                .all(|r| r.category == "交通" && r.version == 2)
        );
        assert!(db.bulk(rev, all.clone(), None).is_err());
        db.bulk(rev + 1, all.clone(), None).unwrap();
        assert!(matches!(
            db.restore_deleted(rev + 1, all.clone()),
            Err(Failure::Conflict)
        ));
        assert!(matches!(
            db.restore_deleted(rev + 2, vec!["other".into(), "refund".into()]),
            Err(Failure::RefundConstraint)
        ));
        assert_eq!(db.search(&Filter::default()).unwrap().count, 0);
        db.apply(Change::RestoreDeleted {
            revision: rev + 2,
            ids: all.clone(),
        })
        .unwrap();
        let restored = db.search(&Filter::default()).unwrap();
        assert_eq!(restored.count, 3);
        assert!(restored.rows.iter().all(|r| r.version == 4));
        assert!(db.restore_deleted(rev + 3, all.clone()).is_err());
        db.bulk(rev + 3, all, None).unwrap();
        let trash = db
            .search(&Filter {
                keyword: "无匹配".into(),
                ..Default::default()
            })
            .unwrap()
            .deleted;
        assert_eq!(trash.len(), 3);
        assert!(matches!(
            db.purge(rev + 4, vec!["parent".into(), "other".into()]),
            Err(Failure::RefundConstraint)
        ));
        assert!(db.purge(rev + 3, vec!["other".into()]).is_err());
        assert_eq!(db.search(&Filter::default()).unwrap().deleted.len(), 3);
        db.apply(Change::Purge {
            revision: rev + 4,
            ids: trash.iter().map(|b| b.id.clone()).collect(),
        })
        .unwrap();
        assert!(db.search(&Filter::default()).unwrap().deleted.is_empty());
        assert!(db.save("parent", &e).is_err());
        assert!(
            !db.0
                .prepare("PRAGMA foreign_key_check")
                .unwrap()
                .exists([])
                .unwrap()
        );
        assert!(
            trash
                .iter()
                .all(|r| r.deleted.len() == 19 && r.category == "交通")
        );
        assert_eq!(db.search(&Filter::default()).unwrap().count, 0);
        drop(db);
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn overview_uses_full_month() {
        let p = temp();
        let mut db = Ledger::open(&p).unwrap();
        let f = Filter {
            month_offset: Some(0),
            ..Default::default()
        };
        let (start, end) = db.search(&f).unwrap().range.unwrap();
        let mut e = Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            day: start.clone(),
            category: "餐饮".into(),
            fen: 29,
            note: String::new(),
        };
        for i in 0..31 {
            db.save(&format!("e{i}"), &e).unwrap();
        }
        e.day = end.clone();
        e.income = true;
        e.category = "工资".into();
        db.save("income", &e).unwrap();
        e.day = db
            .search(&Filter {
                month_offset: Some(-1),
                ..Default::default()
            })
            .unwrap()
            .range
            .unwrap()
            .1;
        db.save("previous", &e).unwrap();
        let m = db.search(&f).unwrap();
        assert_eq!(
            (m.count, m.expense, m.income, m.rows.len()),
            (32, 899, 29, 30)
        );
        let snapshot = db
            .search(&Filter {
                start: Some(start.clone()),
                end: Some(end.clone()),
                income: Some(false),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(snapshot.revision, db.revision().unwrap());
        assert_eq!(snapshot.category_counts["餐饮"], 31);
        assert_eq!(
            snapshot.source_counts.values().sum::<usize>(),
            snapshot.count
        );
        assert_eq!(snapshot.categories["餐饮"], 899);
        assert_eq!(m.categories["餐饮"], 899);
        assert_eq!(m.daily[&start], 899);
        assert_eq!(m.rows[0].day, end);
        drop(db);
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn filtered_pages_and_exact_totals() {
        let p = temp();
        let mut db = Ledger::open(&p).unwrap();
        let mut e = Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            day: "2026-01-01".into(),
            category: "餐饮".into(),
            fen: 29,
            note: "面包100%_A".into(),
        };
        for i in 0..101 {
            db.save(&format!("{i:03}"), &e).unwrap();
        }
        e.income = true;
        e.category = "工资".into();
        db.save("salary", &e).unwrap();
        let mut f = Filter {
            start: Some(e.day.clone()),
            end: Some(e.day.clone()),
            keyword: "面包100%_a".into(),
            income: Some(false),
            category: Some("餐饮".into()),
            ..Default::default()
        };
        let first = db.search(&f).unwrap();
        assert_eq!(
            (first.count, first.pages(), first.expense, first.income),
            (101, 4, 2929, 0)
        );
        assert_eq!(first.rows[0].id, "100");
        f.page = 99;
        let last = db.search(&f).unwrap();
        assert_eq!((last.page, last.rows.len()), (3, 11));
        assert_eq!(last.rows.last().unwrap().id, "000");
        f.keyword = "%X".into();
        assert_eq!(db.search(&f).unwrap().count, 0);
        f = Filter::default();
        assert_eq!(db.search(&f).unwrap().income, 29);
        f.end = Some("2025-12-31".into());
        assert_eq!(db.search(&f).unwrap().count, 0);
        drop(db);
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn edit_and_soft_delete_guard_versions() {
        let p = temp();
        let mut db = Ledger::open(&p).unwrap();
        let mut e = Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            day: "2026-01-01".into(),
            fen: 29,
            note: "午餐".into(),
            category: "餐饮".into(),
        };
        db.save("a", &e).unwrap();
        let old = db.recent().unwrap().remove(0);
        e.income = true;
        assert!(matches!(db.modify(&old, Some(&e)), Err(Failure::Write)));
        assert_eq!(db.recent().unwrap(), vec![old.clone()]);
        e.category = "工资".into();
        e.fen = 101;
        db.modify(&old, Some(&e)).unwrap();
        assert!(matches!(db.modify(&old, None), Err(Failure::Conflict)));
        assert!(matches!(
            db.modify(&old, Some(&old.entry)),
            Err(Failure::Conflict)
        ));
        let current = db.recent().unwrap().remove(0);
        assert_eq!(current.entry, e);
        assert_eq!(current.version, 2);
        db.modify(&current, None).unwrap();
        assert!(matches!(db.modify(&current, None), Err(Failure::Conflict)));
        drop(db);
        let db = Ledger::open(&p).unwrap();
        assert!(db.recent().unwrap().is_empty());
        assert_eq!(db.revision().unwrap(), 3);
        assert_eq!(
            db.0.query_row(
                "SELECT version FROM entries WHERE id='a' AND deleted_at IS NOT NULL",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            3
        );
        drop(db);
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn nested_directory_creation_and_collision() {
        let root = temp();
        let dir = root.join("账本").join("data");
        let path = dir.join("ledger.sqlite3");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("账本"), b"keep").unwrap();
        let w = Worker::start(path.clone()).unwrap();
        let Err(Failure::Unavailable(msg)) = w.request(None).unwrap().recv().unwrap() else {
            panic!("expected directory error")
        };
        assert!(msg.contains(&dir.display().to_string()));
        w.shutdown().unwrap();
        assert_eq!(std::fs::read(root.join("账本")).unwrap(), b"keep");
        std::fs::remove_file(root.join("账本")).unwrap();
        let w = Worker::start(path).unwrap();
        assert!(
            w.request(None)
                .unwrap()
                .recv()
                .unwrap()
                .unwrap()
                .rows
                .is_empty()
        );
        w.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn special_event_roundtrip() {
        let p = temp();
        let mut db = Ledger::open(&p).unwrap();
        let mut e = Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            day: "2026-11-01".into(),
            category: "餐饮".into(),
            fen: 10000,
            note: String::new(),
        };
        db.save("p", &e).unwrap();
        e.fen = 3000;
        let refund =
            Change::CreateSpecial("r".into(), e.clone(), Special::Refund(Some("p".into())));
        db.apply(refund.clone()).unwrap();
        db.apply(refund).unwrap();
        db.apply(Change::CreateSpecial(
            "t".into(),
            e.clone(),
            Special::Transfer,
        ))
        .unwrap();
        assert_eq!(db.revision().unwrap(), 3);
        drop(db);
        let mut db = Ledger::open(&p).unwrap();
        let all = db.search(&Filter::default()).unwrap();
        assert_eq!((all.count, all.expense, all.transfers), (3, 7000, 3000));
        let f = Filter {
            income: Some(false),
            ..Default::default()
        };
        let m = db.search(&f).unwrap();
        assert_eq!(m.count, 2);
        let r = m.rows.iter().find(|r| r.id == "r").unwrap();
        assert_eq!(r.special, Some(Special::Refund(Some("p".into()))));
        e.fen = 10001;
        assert!(matches!(
            db.modify(r, Some(&e)),
            Err(Failure::RefundConstraint)
        ));
        let parent = m.rows.iter().find(|r| r.id == "p").unwrap();
        assert!(matches!(
            db.modify(parent, None),
            Err(Failure::RefundConstraint)
        ));
        e.fen = 7001;
        assert!(matches!(
            db.apply(Change::CreateSpecial(
                "extra".into(),
                e.clone(),
                Special::Refund(Some("p".into()))
            )),
            Err(Failure::RefundConstraint)
        ));
        e.fen = 4000;
        db.modify(r, Some(&e)).unwrap();
        assert_eq!(db.search(&f).unwrap().expense, 6000);
        drop(db);
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn merchant_search_and_intraday_order_keep_unknown_time_last() {
        let path = temp();
        let mut db = Ledger::open(&path).unwrap();
        for n in 1..=5 {
            db.save(
                &format!("order-{n}"),
                &Entry {
                    merchant: None,
                    occurred_time: None,
                    day: "2026-01-01".into(),
                    income: false,
                    category: "餐饮".into(),
                    fen: n,
                    note: if n == 4 { "CAFE".into() } else { String::new() },
                },
            )
            .unwrap();
        }
        let ids: Vec<_> = db.recent().unwrap().into_iter().map(|r| r.id).collect();
        for (id, time) in ids.iter().zip([
            None,
            Some("00:00:00"),
            Some("18:30:00"),
            Some("18:30:00"),
            Some("09:00:00"),
        ]) {
            db.0.execute("UPDATE entries SET occurred_time=?1, merchant=CASE WHEN amount_fen IN (2,4) THEN 'Cafe 门店' END WHERE id=?2",params![time,id]).unwrap();
        }
        assert_eq!(
            db.recent()
                .unwrap()
                .iter()
                .map(|r| &r.id)
                .collect::<Vec<_>>(),
            [2, 3, 4, 1, 0].map(|i| &ids[i])
        );
        for keyword in ["cafe", "门店"] {
            let m = db
                .search(&Filter {
                    keyword: keyword.into(),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!((m.count, m.expense), (2, 6));
        }
        db.0.execute("UPDATE entries SET merchant=NULL WHERE amount_fen=4", [])
            .unwrap();
        let m = db
            .search(&Filter {
                keyword: "cafe".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!((m.count, m.expense), (2, 6));
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn upgrade_v6_keeps_unknown_details_and_validates_clock() {
        let path = temp();
        let db = Connection::open(&path).unwrap();
        for sql in [
            include_str!("../migrations/0001_init.sql"),
            IMPORT_SCHEMA,
            EVENT_SCHEMA,
            IMPORT_EVENTS,
            DIGEST_SCHEMA,
            FORMAT_SCHEMA,
        ] {
            db.execute_batch(sql).unwrap();
        }
        db.execute_batch("INSERT INTO import_batches(id,template,base_revision) VALUES('b','ledger-v1',0);INSERT INTO import_rows(batch_id,source_line,account,external_id,reason) VALUES('b',1,'a','x','跳过');").unwrap();
        drop(db);
        let db = Ledger::open(&path).unwrap();
        assert!(
            db.0.query_row(
                "SELECT merchant IS NULL AND occurred_time IS NULL FROM import_rows",
                [],
                |r| r.get::<_, bool>(0)
            )
            .unwrap()
        );
        for bad in ["24:00:00", "12:60:00", "09:00:60", "9:00:00", "00:00:00\0x"] {
            assert!(
                db.0.execute("UPDATE import_rows SET occurred_time=?1", [bad])
                    .is_err()
            );
        }
        assert!(
            db.0.execute("UPDATE import_rows SET merchant='  '", [])
                .is_err()
        );
        for valid in ["00:00:00", "23:59:59"] {
            assert_eq!(
                db.0.execute("UPDATE import_rows SET occurred_time=?1", [valid])
                    .unwrap(),
                1
            );
        }
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn upgrade_v3_preserves_receipts_and_event_identity() {
        let path = temp();
        let db = Connection::open(&path).unwrap();
        for sql in [
            include_str!("../migrations/0001_init.sql"),
            IMPORT_SCHEMA,
            EVENT_SCHEMA,
        ] {
            db.execute_batch(sql).unwrap();
        }
        db.execute_batch("INSERT INTO import_batches(id,template,base_revision) VALUES('b','ledger-v1',0);INSERT INTO import_rows(batch_id,source_line,account,external_id,reason) VALUES('b',1,'a','x','跳过');").unwrap();
        drop(db);
        let db = Ledger::open(&path).unwrap();
        assert_eq!(db.batch_rows("b").unwrap()[0].action, Err("跳过".into()));
        assert_eq!(
            db.0.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            9
        );
        assert!(
            db.0.execute(
                "UPDATE import_rows SET original_account='a',original_external_id='x'",
                []
            )
            .is_err()
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn migrate_v2_linked_refund_invariants() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../migrations/0001_init.sql"))
            .unwrap();
        db.execute_batch(IMPORT_SCHEMA).unwrap();
        db.execute_batch("INSERT INTO categories VALUES ('c','expense','餐饮','餐饮',1),('d','expense','交通','交通',1);
        INSERT INTO entries(id,kind,amount_fen,occurred_day,category_id,note) VALUES('a','expense',10000,'2026-11-01','c','');
        INSERT INTO operations(operation_id,result_id) VALUES('op','a');
        PRAGMA foreign_keys=OFF;").unwrap();
        let tx = db.transaction().unwrap();
        tx.execute_batch(include_str!("../migrations/0003_events.sql"))
            .unwrap();
        assert!(
            !tx.prepare("PRAGMA foreign_key_check")
                .unwrap()
                .exists([])
                .unwrap()
        );
        tx.commit().unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        let refund = |id: &str, n: i64, category: &str| {
            db.execute("INSERT INTO entries(id,kind,amount_fen,occurred_day,category_id,note,original_id) VALUES(?1,'refund',?2,'2026-12-01',?3,'','a')",params![id,n,category])
        };
        refund("b", 3000, "c").unwrap();
        assert!(refund("x", 7001, "c").is_err());
        assert!(refund("x", 1, "d").is_err());
        refund("f", 7000, "c").unwrap();
        for change in [
            "deleted_at=CURRENT_TIMESTAMP",
            "amount_fen=9999",
            "kind='transfer'",
            "category_id='d'",
        ] {
            assert!(
                db.execute(&format!("UPDATE entries SET {change} WHERE id='a'"), [])
                    .is_err()
            );
        }
        assert!(
            db.execute("UPDATE entries SET amount_fen=3001 WHERE id='b'", [])
                .is_err()
        );
        db.execute_batch("UPDATE entries SET deleted_at=CURRENT_TIMESTAMP WHERE id='f'; UPDATE entries SET amount_fen=3000 WHERE id='a';
        INSERT INTO entries(id,kind,amount_fen,occurred_day,note) VALUES('t','transfer',200,'2026-11-01','');").unwrap();
        assert!(
            db.execute("UPDATE entries SET deleted_at=NULL WHERE id='f'", [])
                .is_err()
        );
        assert!(
            !db.prepare("PRAGMA foreign_key_check")
                .unwrap()
                .exists([])
                .unwrap()
        );
    }
    #[test]
    fn migrate_import_with_verified_snapshot() {
        for collision in [false, true] {
            let dir = temp();
            std::fs::create_dir(&dir).unwrap();
            let p = dir.join("ledger.db");
            let db = Connection::open(&p).unwrap();
            db.execute_batch(include_str!("../migrations/0001_init.sql"))
                .unwrap();
            db.execute_batch("UPDATE ledger_meta SET revision=7;INSERT INTO categories VALUES('c','income','工资','工资',1);INSERT INTO entries(id,kind,amount_fen,occurred_day,category_id,note) VALUES('a','income',123,'2024-01-01','c','test')").unwrap();
            if collision {
                db.execute_batch("CREATE TABLE import_rows(x)").unwrap();
            }
            drop(db);
            let opened = Ledger::open(&p);
            assert_eq!(opened.is_err(), collision);
            drop(opened);
            let copy = std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .find(|p| p.extension().unwrap() == "sqlite")
                .unwrap();
            for (path, version) in [(copy, 1), (p, if collision { 1 } else { 9 })] {
                let db =
                    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
                assert_eq!(
                    db.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
                        .unwrap(),
                    version
                );
                assert_eq!(
                    db.query_row("SELECT amount_fen FROM entries WHERE id='a'", [], |r| r
                        .get::<_, i64>(0))
                        .unwrap(),
                    123
                );
                assert_eq!(
                    db.prepare("SELECT 1 FROM sqlite_schema WHERE name='import_batches'")
                        .unwrap()
                        .exists([])
                        .unwrap(),
                    version >= 2
                );
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
    #[test]
    fn worker_restore_rejects_stale_confirmation_and_retains_import_identity() {
        let path = temp();
        let backup = temp();
        let safety = temp();
        let worker = Worker::start(path.clone()).unwrap();
        let b = sample_batch();
        let post = |batch| worker.post_batch(batch).unwrap().recv().unwrap();
        assert_eq!(post(b.clone()).unwrap(), Receipt::Committed);
        worker
            .snapshot(backup.clone())
            .unwrap()
            .recv()
            .unwrap()
            .unwrap();
        let inspect = || {
            worker
                .inspect_restore(backup.clone())
                .unwrap()
                .recv()
                .unwrap()
                .unwrap()
        };
        let restore = |(info, revision)| {
            worker
                .restore(backup.clone(), info, revision, safety.clone())
                .unwrap()
                .recv()
                .unwrap()
        };
        let first = inspect();
        let mut other = b.clone();
        other.id = "later".into();
        other.revision = 1;
        other.rows[0].external_id = "2".into();
        assert_eq!(post(other).unwrap(), Receipt::Committed);
        assert!(restore(first).is_err());
        assert!(!safety.exists());
        restore(inspect()).unwrap();
        assert_eq!(Snapshot::inspect(&safety).unwrap().count, 2);
        assert_eq!(
            worker
                .batch_rows(b.id.clone())
                .unwrap()
                .recv()
                .unwrap()
                .unwrap(),
            b.rows
        );
        assert_eq!(post(b.clone()).unwrap(), Receipt::Replayed);
        let mut again = b;
        again.id = "new".into();
        again.revision = 3;
        assert!(post(again).unwrap_err().contains("UNIQUE"));
        assert_eq!(
            worker.request(None).unwrap().recv().unwrap().unwrap().count,
            1
        );
        assert_eq!(inspect().1, 3);
        worker.shutdown().unwrap();
        for p in [path.with_extension("lock"), path, backup, safety] {
            std::fs::remove_file(p).unwrap()
        }
    }
    fn sample_batch() -> Batch {
        Batch {
            id: "lost".into(),
            format: None,
            file_digest: None,
            revision: 0,
            rows: vec![Posting {
                source_category: None,
                event: None,
                line: 3,
                account: "a".into(),
                external_id: "1".into(),
                action: Ok(Entry {
                    merchant: None,
                    occurred_time: None,
                    income: true,
                    day: "2024-02-29".into(),
                    category: "工资".into(),
                    fen: 100,
                    note: String::new(),
                }),
            }],
        }
    }
    #[test]
    fn worker_batch_receipt_after_lost_reply() {
        let path = temp();
        let worker = Worker::start(path.clone()).unwrap();
        let b = sample_batch();
        drop(worker.post_batch(b.clone()).unwrap());
        let history = worker.batch_rows(b.id.clone()).unwrap();
        let retry = worker.post_batch(b.clone()).unwrap();
        let list = worker.request(None).unwrap();
        worker.shutdown().unwrap();
        assert_eq!(history.recv().unwrap().unwrap(), b.rows);
        assert_eq!(retry.recv().unwrap().unwrap(), Receipt::Replayed);
        assert_eq!(list.recv().unwrap().unwrap().count, 1);
        std::fs::remove_file(path.with_extension("lock")).unwrap();
        std::fs::remove_file(path).unwrap();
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
