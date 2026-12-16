use super::ImportEvent;
use super::{Batch, Entry, Ledger, Posting, Receiver, Result, Worker};
use crate::import::{Candidate, Decision, Original, Outcome, Peer, compare};
use std::collections::{HashMap, HashSet};
#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    New,
    Existing,
    Conflict,
    Possible,
    Manual,
    Invalid,
    Review,
    Skipped,
}
#[derive(Debug)]
pub struct Item {
    pub source: Candidate,
    pub status: Status,
    pub reason: String,
    pub counterpart: Option<Entry>,
    selected: Option<bool>,
    category_override: Option<String>,
}
impl Item {
    pub fn editable_category(&self) -> Option<&str> {
        if self.source.event.is_some()
            || self.source.account == super::transfer::LOCAL
            || !matches!(self.status, Status::New | Status::Possible | Status::Manual)
        {
            return None;
        }
        match &self.source.state {
            Outcome::Ready(e) => Some(self.category_override.as_deref().unwrap_or(&e.category)),
            _ => None,
        }
    }
    pub fn set_category(&mut self, name: &str) -> Result<()> {
        if self.editable_category().is_none() || name.trim().is_empty() {
            return Err("该行不能修改分类".into());
        }
        if let Outcome::Ready(e) = &self.source.state {
            self.category_override = (e.category != name).then(|| name.to_owned());
        }
        Ok(())
    }
    pub fn selected(&self) -> Option<bool> {
        self.selected
    }
}
#[derive(Default, Debug)]
pub struct Totals {
    pub count: usize,
    pub pending: usize,
    pub pending_possible: usize,
    pub income: i128,
    pub expense: i128,
    pub refunds: i128,
    pub transfers: i128,
}
impl Totals {
    pub(super) fn record(&mut self, kind: &str, amount: i64) {
        let fen = i128::from(amount);
        self.count += 1;
        match kind {
            "income" => self.income += fen,
            "expense" => self.expense += fen,
            "refund" => {
                self.refunds += fen;
                self.expense -= fen;
            }
            "transfer" => self.transfers += fen,
            _ => unreachable!("invalid posting kind"),
        }
    }
}
#[derive(Debug)]
pub enum FilePreview {
    New(Preview),
    Previous {
        id: String,
        details: Vec<Posting>,
        history: Vec<super::History>,
    },
}
#[derive(Debug)]
pub struct Preview {
    format: Option<crate::import::StatementFormat>,
    file_digest: Option<[u8; 32]>,
    pub items: Vec<Item>,
    id: String,
    revision: i64,
}
impl Preview {
    pub fn batch_id(&self) -> &str {
        &self.id
    }
    pub fn choose(&mut self, index: usize, keep: bool) -> Result<()> {
        let item = self.items.get_mut(index).ok_or("无效行")?;
        if keep && !matches!(item.status, Status::New | Status::Possible | Status::Manual) {
            return Err("该行不能直接入账".into());
        }
        item.selected = Some(keep);
        Ok(())
    }
    pub fn totals(&self) -> Totals {
        let mut t = Totals::default();
        for i in &self.items {
            match i.selected {
                None => {
                    t.pending += 1;
                    if i.status == Status::Possible {
                        t.pending_possible += 1;
                    }
                }
                Some(true) => {
                    if let Outcome::Ready(e) = &i.source.state {
                        let kind = match &i.source.event {
                            Some(ImportEvent::Refund(_)) => "refund",
                            Some(ImportEvent::Transfer) => "transfer",
                            None if e.income => "income",
                            None => "expense",
                        };
                        t.record(kind, e.fen);
                    }
                }
                _ => {}
            }
        }
        t
    }
    pub fn batch(&self) -> Result<Batch> {
        let t = self.totals();
        if t.pending > 0 || t.count == 0 {
            return Err("请核对所有问题行并至少选择一笔交易".into());
        }
        let mut rows = Vec::new();
        for i in &self.items {
            let c = &i.source;
            let action = match (&c.state, i.selected) {
                (Outcome::Ready(e), Some(true)) => {
                    let mut posted = e.clone();
                    if let Some(name) = &i.category_override {
                        posted.category = name.clone();
                    }
                    Ok(posted)
                }
                (_, Some(false)) => Err(if i.reason.is_empty() {
                    "用户跳过".into()
                } else {
                    i.reason.clone()
                }),
                _ => return Err("无效选择".into()),
            };
            rows.push(Posting {
                source_category: match &c.state {
                    Outcome::Ready(e) if action.is_ok() && i.category_override.is_some() => {
                        Some(e.category.clone())
                    }
                    _ => None,
                },
                event: if action.is_ok() {
                    c.event.clone()
                } else {
                    None
                },
                line: c.line as i64,
                account: c.account.clone(),
                external_id: c.external_id.clone(),
                action,
            });
        }
        Ok(Batch {
            id: self.id.clone(),
            format: self.format,
            file_digest: self.file_digest,
            revision: self.revision,
            rows,
        })
    }
}
impl Worker {
    pub fn preview_file(
        &self,
        rows: Vec<Candidate>,
        format: crate::import::StatementFormat,
        digest: [u8; 32],
    ) -> Result<Receiver<Result<FilePreview>>> {
        self.with_ledger(move |db| {
            if let Some(id) = super::batch::find_file(&db.0, &digest)? {
                return Ok(FilePreview::Previous {
                    details: db.batch_rows(&id)?,
                    history: db.history(0).map_err(|e| e.to_string())?,
                    id,
                });
            }
            let mut p = db.preview(rows).map_err(|e| e.to_string())?;
            p.format = Some(format);
            p.file_digest = Some(digest);
            Ok(FilePreview::New(p))
        })
    }
    pub fn preview(&self, rows: Vec<Candidate>) -> Result<Receiver<Result<Preview>>> {
        self.with_ledger(move |db| db.preview(rows).map_err(|e| e.to_string()))
    }
}
impl Ledger {
    pub(super) fn preview(&mut self, rows: Vec<Candidate>) -> rusqlite::Result<Preview> {
        let tx = self.0.transaction()?;
        let (id, revision) = tx.query_row(
            "SELECT lower(hex(randomblob(16))),revision FROM ledger_meta WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let categories: HashSet<_> = super::categories::read(&tx)?
            .items
            .into_iter()
            .filter(|c| c.active)
            .map(|c| (c.income, c.name))
            .collect();
        let mut local = tx.prepare(
            "SELECT e.id,e.kind='income',e.occurred_day,coalesce(c.name,''),e.amount_fen,e.note,e.kind,e.original_id,p.account,p.external_id,e.merchant AS merchant,e.occurred_time AS occurred_time
            FROM entries e LEFT JOIN categories c ON c.id=e.category_id LEFT JOIN import_rows p ON p.entry_id=e.original_id WHERE e.id=?1",
        )?;
        let mut purged = HashSet::new();
        let mut removed=tx.prepare("SELECT 1 FROM bill_ids b WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM entries e WHERE e.id=b.id)")?;
        let mut special_ids = HashSet::new();
        let mut keys = HashSet::new();
        let mut original = HashMap::new();
        let mut live = HashMap::new();
        let mut lines = HashMap::new();
        let mut q=tx.prepare("SELECT entry_id,kind='income',occurred_day,coalesce(source_category,category),amount_fen,note,kind,NULL,original_account,original_external_id,merchant,occurred_time FROM import_rows WHERE account=?1 AND external_id=?2 AND entry_id IS NOT NULL AND account<>'' AND external_id<>''")?;
        for c in &rows {
            if let Outcome::Ready(e) = &c.state {
                lines.insert(c.line, e);
                keys.insert((e.day.clone(), e.income, e.fen));
                if !c.account.is_empty() && !c.external_id.is_empty() {
                    // Include tombstones: a merge must never resurrect a deleted entry.
                    let mut cursor = if c.account == super::transfer::LOCAL {
                        if removed.exists([&c.external_id])? {
                            purged.insert(c.line);
                            continue;
                        }
                        local.query([&c.external_id])?
                    } else {
                        q.query([&c.account, &c.external_id])?
                    };
                    if let Some(r) = cursor.next()? {
                        let event = match r.get::<_, String>(6)?.as_str() {
                            "transfer" => Some(ImportEvent::Transfer),
                            "refund" => {
                                let local = r.get::<_, Option<String>>(7)?;
                                let key = r.get::<_, Option<String>>(8)?.zip(r.get(9)?).filter(
                                    |(a, id): &(String, String)| !a.is_empty() && !id.is_empty(),
                                );
                                Some(ImportEvent::Refund(key.or_else(|| {
                                    local.map(|id| (super::transfer::LOCAL.into(), id))
                                })))
                            }
                            _ => None,
                        };
                        if event != c.event {
                            special_ids.insert(c.line);
                            continue;
                        }
                        original
                            .insert((c.account.as_str(), c.external_id.as_str()), read_peer(r)?);
                    }
                }
            }
        }
        let mut active=tx.prepare("SELECT e.id,kind='income',occurred_day,name,amount_fen,note,merchant,occurred_time FROM entries e JOIN categories c ON c.id=e.category_id WHERE deleted_at IS NULL AND kind IN ('income','expense') ORDER BY occurred_day DESC,e.occurred_time DESC,e.id DESC")?;
        let mut cursor = active.query([])?;
        while !keys.is_empty() {
            let Some(r) = cursor.next()? else { break };
            let day: String = r.get(2)?;
            if keys.remove(&(day, r.get(1)?, r.get(4)?)) {
                let (id, e) = read_peer(r)?;
                live.insert(id, e);
            }
        }
        let originals: Vec<_> = original
            .iter()
            .map(|(&(account, external_id), (id, entry))| Original {
                id,
                account,
                external_id,
                entry,
            })
            .collect();
        let decisions = compare(
            &rows,
            &originals,
            live.iter().map(|(id, e)| (id.as_str(), e)),
        );
        let details: Vec<_> = rows
            .iter()
            .zip(decisions)
            .map(|(c, d)| {
if purged.contains(&c.line){return (Status::Conflict,"该本地编号已彻底删除".to_owned(),None,None);}
                if special_ids.contains(&c.line)
                {
                    return (
                        Status::Conflict,
                        "编号相同，但事件类型或关联原单不同".to_owned(),
                        None,
                        None,
                    );
                }
                let unavailable = matches!(&c.state, Outcome::Ready(e)
                    if c.event!=Some(ImportEvent::Transfer) && !categories.contains(&(e.income, e.category.clone())));
                let (status, reason, peer, selected) = match d {
                    Decision::New | Decision::Possible(_) if unavailable => (
                        Status::Review,
                        "分类不存在或已停用，请先添加或启用分类",
                        None,
                        None,
                    ),
                    Decision::New if c.manual_only && c.event==Some(ImportEvent::Transfer) => (Status::Manual,"仅本人账户之间划转才可勾选，不计入收支",None,None),
                    Decision::New if c.manual_only && c.event.is_none() && matches!(&c.state,Outcome::Ready(e) if !e.income) => (Status::Manual,"仅实际缴费支出可勾选，自有账户充值或已记消费请跳过",None,None),
                    Decision::New if c.manual_only && c.event.is_none() => (Status::Manual,"请确认属于实际收入，代收或垫付返还请跳过",None,None),
                    Decision::New if c.manual_only => (Status::Manual,"未关联原单，请确认退款金额及到账日期后保留",None,None),
                    Decision::New => (Status::New, "", None, Some(true)),
                    Decision::Possible(p) => (Status::Possible, "疑似重复", Some(p), None),
                    Decision::Conflict(p) => (Status::Conflict, "编号冲突", Some(p), None),
                    Decision::Existing(p) => (Status::Existing, "已存在", Some(p), Some(false)),
                    Decision::NotReady => match &c.state {
                        Outcome::Invalid(s) => (Status::Invalid, *s, None, None),
                        Outcome::Review(s) => (Status::Review, *s, None, None),
                        Outcome::Skipped(s) => (Status::Skipped, *s, None, Some(false)),
                        _ => unreachable!(),
                    },
                };
                let (reason, counterpart) = match peer {
                    None => (reason.to_owned(), None),
                    Some(Peer::Line(n)) => (
                        format!("{reason}：源行 {n}"),
                        lines.get(&n).copied().cloned(),
                    ),
                    Some(Peer::Stored(id)) => (
                        format!("{reason}：账单 {id}"),
                        if status == Status::Possible {
                            live.get(id).cloned()
                        } else {
                            original
                                .get(&(c.account.as_str(), c.external_id.as_str()))
                                .map(|x| x.1.clone())
                        },
                    ),
                };
                (status, reason, counterpart, selected)
            })
            .collect();
        let items = rows
            .into_iter()
            .zip(details)
            .map(|(source, (status, reason, counterpart, selected))| Item {
                category_override: None,
                source,
                status,
                reason,
                counterpart,
                selected,
            })
            .collect();
        Ok(Preview {
            format: None,
            file_digest: None,
            items,
            id,
            revision,
        })
    }
}
fn read_peer(r: &rusqlite::Row<'_>) -> rusqlite::Result<(String, Entry)> {
    Ok((
        r.get(0)?,
        Entry {
            merchant: r.get("merchant")?,
            occurred_time: r.get("occurred_time")?,
            income: r.get(1)?,
            day: r.get(2)?,
            category: r.get(3)?,
            fen: r.get(4)?,
            note: r.get(5)?,
        },
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::{ledger_v1, read_csv};
    #[test]
    fn classification_preserves_source_and_receipt() {
        let path = super::super::tests::temp();
        let mut db = Ledger::open(&path).unwrap();
        let sample = || {
            crate::import::alipay::decode(crate::import::alipay::tests::sample().as_bytes())
                .unwrap()
        };
        let mut p = db.preview(sample()).unwrap();
        let original = p.items[0].editable_category().unwrap().to_owned();
        let new = if original == "交通" {
            "购物"
        } else {
            "交通"
        };
        p.items[0].set_category(new).unwrap();
        let mut b = p.batch().unwrap();
        assert_eq!(b.rows[0].source_category.as_ref(), Some(&original));
        assert_eq!(b.rows[0].action.as_ref().unwrap().category, new);
        db.post_batch(&b).unwrap();
        assert_eq!(db.post_batch(&b).unwrap(), super::super::Receipt::Replayed);
        b.rows[0].source_category = None;
        assert!(db.post_batch(&b).is_err());
        let mut again = db.preview(sample()).unwrap();
        assert_eq!(again.items[0].status, Status::Existing);
        assert!(again.items[0].set_category(new).is_err());
    }
    #[test]
    fn mixed_files_post_only_confirmed_source_rows() {
        use crate::import::{alipay, decode_workbook, wallet_sheet};
        let mut csv = alipay::tests::sample();
        for (id, amount, kind, direction, status) in [
            ("13", "1.201", "餐饮美食", "支出", "交易成功"),
            ("14", "1.20", "餐饮美食", "支出", "交易成功"),
            ("15", "0.30", "退款", "不计收支", "退款成功"),
        ] {
            csv.push_str(&format!(
                "2024-02-29 23:59:00,{kind},,,早餐,{direction},{amount},,{status},{id},999,,\r\n"
            ));
        }
        let sheet = wallet_sheet(&[
            ("1.20", "商户消费", "支付成功", "支出", "00012"),
            ("1.201", "商户消费", "支付成功", "支出", "13"),
            ("1.20", "商户消费", "支付成功", "支出", "14"),
            ("0.30", "退款", "退款成功", "收入", "15"),
        ]);
        for (rows, start) in [
            (alipay::decode(csv.as_bytes()).unwrap(), 4),
            (decode_workbook(&sheet).unwrap(), 19),
        ] {
            let path = super::super::tests::temp();
            let mut db = Ledger::open(&path).unwrap();
            let mut p = db.preview(rows).unwrap();
            assert_eq!(
                p.items.iter().map(|i| &i.status).collect::<Vec<_>>(),
                [
                    &Status::New,
                    &Status::Invalid,
                    &Status::Possible,
                    &Status::Manual
                ]
            );
            assert_eq!(p.items[1].source.line, start + 1);
            assert!(!p.items[1].reason.is_empty());
            assert!(p.choose(1, true).is_err());
            p.choose(1, false).unwrap();
            p.choose(2, true).unwrap();
            assert!(p.batch().is_err());
            p.choose(3, true).unwrap();
            let batch = p.batch().unwrap();
            assert_eq!(p.totals().expense, 210);
            let counts = |db: &Ledger| {
                db.0.query_row("SELECT (SELECT count(*) FROM entries),(SELECT count(*) FROM import_rows),(SELECT count(*) FROM import_batches)",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?))).unwrap()
            };
            assert_eq!(counts(&db), (0, 0, 0));
            db.post_batch(&batch).unwrap();
            assert_eq!(counts(&db), (3, 4, 1));
            let actual=db.0.prepare("SELECT source_line,external_id,e.kind,e.amount_fen FROM import_rows r JOIN entries e ON e.id=r.entry_id ORDER BY source_line").unwrap().query_map([],|r|Ok((r.get::<_,i64>(0)? as usize,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?))).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
            assert_eq!(
                actual,
                [
                    (start, "00012".into(), "expense".into(), 120),
                    (start + 2, "14".into(), "expense".into(), 120),
                    (start + 3, "15".into(), "refund".into(), 30)
                ]
            );
            drop(db);
            std::fs::remove_file(path).unwrap();
        }
    }
    #[test]
    fn mixed_platform_manual_choices_and_replay() {
        let path = super::super::tests::temp();
        let mut db = Ledger::open(&path).unwrap();
        let load = || {
            [
                ("alipay:demo", 19, 1000, false, None, false),
                ("wechat:pay", 19, 1000, false, None, false),
                (
                    "alipay:demo",
                    20,
                    200,
                    false,
                    Some(ImportEvent::Refund(None)),
                    true,
                ),
                ("wechat:pay", 20, 500, true, None, true),
                (
                    "wechat:pay",
                    21,
                    300,
                    false,
                    Some(ImportEvent::Transfer),
                    true,
                ),
                ("alipay:demo", 21, 400, false, None, true),
            ]
            .into_iter()
            .map(
                |(account, line, fen, income, event, manual_only)| Candidate {
                    account: account.into(),
                    line,
                    external_id: line.to_string(),
                    manual_only,
                    state: Outcome::Ready(Entry {
                        merchant: None,
                        occurred_time: None,
                        income,
                        fen,
                        day: "2026-10-01".into(),
                        category: if event == Some(ImportEvent::Transfer) {
                            String::new()
                        } else {
                            "未分类".into()
                        },
                        note: String::new(),
                    }),
                    event,
                },
            )
            .collect::<Vec<_>>()
        };
        let rows = |account: &str| {
            load()
                .into_iter()
                .filter(|c| c.account == account)
                .collect()
        };
        let mut ali = db.preview(rows("alipay:demo")).unwrap();
        assert_eq!((ali.totals().count, ali.totals().pending), (1, 2));
        ali.choose(1, true).unwrap();
        assert!(ali.batch().is_err());
        ali.choose(2, false).unwrap();
        assert_eq!((ali.totals().expense, ali.totals().refunds), (800, 200));
        let batch = ali.batch().unwrap();
        db.post_batch(&batch).unwrap();
        db.post_batch(&batch).unwrap();
        let mut wx = db.preview(rows("wechat:pay")).unwrap();
        assert_eq!(wx.items[0].status, Status::Possible);
        assert_eq!((wx.totals().count, wx.totals().pending), (0, 3));
        for i in 0..3 {
            assert!(wx.batch().is_err());
            wx.choose(i, true).unwrap();
        }
        let t = wx.totals();
        assert_eq!(
            (t.count, t.income, t.expense, t.transfers),
            (3, 500, 1000, 300)
        );
        let batch = wx.batch().unwrap();
        db.post_batch(&batch).unwrap();
        db.post_batch(&batch).unwrap();
        for account in ["alipay:demo", "wechat:pay"] {
            let again = db.preview(rows(account)).unwrap();
            assert!(
                again.items[..2]
                    .iter()
                    .all(|i| i.status == Status::Existing)
            );
            assert_eq!(
                again.items[2].status,
                if account == "alipay:demo" {
                    Status::Manual
                } else {
                    Status::Existing
                }
            );
            assert_eq!(again.totals().count, 0);
        }
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM entries", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            5
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn preview_events_keep_identity() {
        let path = super::super::tests::temp();
        let mut db = Ledger::open(&path).unwrap();
        let rows = || {
            [
                None,
                Some(ImportEvent::Refund(Some((
                    super::super::transfer::LOCAL.into(),
                    "0".into(),
                )))),
                Some(ImportEvent::Transfer),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, event)| Candidate {
                manual_only: false,
                event,
                line: i + 2,
                account: super::super::transfer::LOCAL.into(),
                external_id: i.to_string(),
                state: Outcome::Ready(Entry {
                    merchant: None,
                    occurred_time: None,
                    income: false,
                    day: "2026-10-01".into(),
                    category: if i == 2 {
                        String::new()
                    } else {
                        "餐饮".into()
                    },
                    fen: 100,
                    note: String::new(),
                }),
            })
            .collect::<Vec<_>>()
        };
        let p = db.preview(rows()).unwrap();
        assert_eq!((p.totals().count, p.totals().expense), (3, 0));
        db.post_batch(&p.batch().unwrap()).unwrap();
        assert!(
            db.preview(rows())
                .unwrap()
                .items
                .iter()
                .all(|i| i.status == Status::Existing)
        );
        let m = db.search(&Default::default()).unwrap();
        let ids = m.targets.keys().cloned().collect::<Vec<_>>();
        db.bulk(m.revision, ids.clone(), None).unwrap();
        db.purge(m.revision + 1, ids).unwrap();
        assert!(
            db.preview(rows())
                .unwrap()
                .items
                .iter()
                .all(|i| i.status == Status::Conflict)
        );
        let mut changed = rows();
        changed[1].event = Some(ImportEvent::Refund(None));
        assert_eq!(
            db.preview(changed).unwrap().items[1].status,
            Status::Conflict
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn legacy_local_ids_cannot_alias_special_events() {
        use super::super::Special;
        let path = super::super::tests::temp();
        let mut db = Ledger::open(&path).unwrap();
        let entry = Entry {
            merchant: None,
            occurred_time: None,
            day: "2026-10-01".into(),
            category: "餐饮".into(),
            income: false,
            fen: 100,
            note: String::new(),
        };
        for (id, event) in [
            ("refund", Special::Refund(None)),
            ("transfer", Special::Transfer),
        ] {
            db.save_event(id, &entry, Some(&event)).unwrap();
            let row = Candidate {
                manual_only: false,
                event: None,
                line: 2,
                account: super::super::transfer::LOCAL.into(),
                external_id: id.into(),
                state: Outcome::Ready(entry.clone()),
            };
            let mut p = db.preview(vec![row]).unwrap();
            assert_eq!(p.items[0].status, Status::Conflict);
            assert!(p.choose(0, true).is_err());
            assert_eq!(p.totals().count, 0);
        }
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    #[cfg(windows)]
    fn overlapping_statements_preserve_distinct_equal_payments() {
        let path = super::super::tests::temp();
        let first = "卡,001,2026-01-31,支出,12.30,餐饮,早餐,成功
卡,,2026-01-31,支出,6.00,餐饮,豆浆,成功
";
        let second = format!(
            "{first}卡,002,2026-01-31,支出,12.30,餐饮,午餐,成功
卡,,2026-01-31,支出,6.00,餐饮,咖啡,成功
卡,003,2026-02-01,支出,2.00,交通,公交,成功
"
        );
        let preview = |w: &Worker, body: &str| {
            let csv = format!(
                "账本流水-v1
账户标识,交易号,日期,收支,金额（元）,分类,备注,状态
{body}"
            );
            let rows = ledger_v1(&read_csv(csv.as_bytes()).unwrap()).unwrap();
            w.preview_file(
                rows,
                crate::import::StatementFormat::Ledger,
                crate::import::statement_digest(csv.as_bytes()).unwrap(),
            )
            .unwrap()
            .recv()
            .unwrap()
            .unwrap()
        };
        let w = Worker::start(path.clone()).unwrap();
        let FilePreview::New(a) = preview(&w, first) else {
            panic!()
        };
        w.post_batch(a.batch().unwrap())
            .unwrap()
            .recv()
            .unwrap()
            .unwrap();
        let FilePreview::New(mut b) = preview(&w, &second) else {
            panic!()
        };
        assert_eq!(
            b.items.iter().map(|i| &i.status).collect::<Vec<_>>(),
            [
                &Status::Existing,
                &Status::Possible,
                &Status::Possible,
                &Status::Possible,
                &Status::New
            ]
        );
        assert!(b.batch().is_err());
        assert!(b.choose(0, true).is_err());
        assert_eq!(b.items[1].counterpart.as_ref().unwrap().note, "豆浆");
        b.choose(1, false).unwrap();
        b.choose(2, true).unwrap();
        b.choose(3, true).unwrap();
        assert_eq!((b.totals().count, b.totals().expense), (3, 2030));
        let batch = b.batch().unwrap();
        w.post_batch(batch.clone())
            .unwrap()
            .recv()
            .unwrap()
            .unwrap();
        w.shutdown().unwrap();
        let w = Worker::start(path.clone()).unwrap();
        let FilePreview::Previous {
            id,
            details,
            history,
        } = preview(&w, &second)
        else {
            panic!()
        };
        assert_eq!(id, batch.id);
        assert_eq!(details, batch.rows);
        assert_eq!(history.len(), 2);
        w.shutdown().unwrap();
        let db = Ledger::open(&path).unwrap();
        let all = db.search(&Default::default()).unwrap();
        assert_eq!((all.count, all.expense), (5, 3860));
        let notes =
            db.0.prepare("SELECT note FROM entries ORDER BY rowid")
                .unwrap()
                .query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
        assert_eq!(notes, ["早餐", "豆浆", "午餐", "咖啡", "公交"]);
        drop(db);
        std::fs::remove_file(path.with_extension("lock")).unwrap();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn preview_reimport_and_select() {
        let path = super::super::tests::temp();
        let w = Worker::start(path.clone()).unwrap();
        let load =
            || ledger_v1(&read_csv(&include_bytes!("../ledger-v1.csv")[..]).unwrap()).unwrap();
        let preview = |rows| w.preview(rows).unwrap().recv().unwrap().unwrap();
        let p = preview(load());
        assert_eq!(p.totals().expense, 1230);
        assert_eq!(p.totals().income, 900001);
        w.post_batch(p.batch().unwrap())
            .unwrap()
            .recv()
            .unwrap()
            .unwrap();
        let mut rows = load();
        rows[0].external_id.clear();
        let mut p = preview(rows);
        assert_eq!(p.items[0].status, Status::Possible);
        assert_eq!(p.totals().pending_possible, 1);
        assert_eq!(p.items[0].counterpart.as_ref().unwrap().fen, 1230);
        assert_eq!(p.items[1].status, Status::Existing);
        assert!(p.choose(1, true).is_err());
        assert!(p.batch().is_err());
        p.choose(0, true).unwrap();
        assert_eq!(p.totals().pending_possible, 0);
        assert_eq!(p.totals().count, 1);
        assert!(p.batch().is_ok());
        p.choose(0, false).unwrap();
        assert!(p.batch().is_err());
        w.shutdown().unwrap();
        std::fs::remove_file(path.with_extension("lock")).unwrap();
        std::fs::remove_file(path).unwrap();
    }
}
