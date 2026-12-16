//! Versioned, bounded CSV exchange. The file contains no operation receipts or tombstones.
use super::{Entry, FILTER_BASE, Filter, Ledger, Receiver, Result, Worker, month_range};
use crate::import::{Candidate, MAX_BYTES, MAX_ROWS, Outcome, read_csv, valid_day};
use crate::money::Money;
use rusqlite::params;
use std::{fs::File, io::Write, path::PathBuf};

// Native template account values are trimmed, so this namespace cannot collide with them.
pub(super) const LOCAL: &str = " expenses-track/local-v1";
use super::ImportEvent;
const V2: [&str; 11] = [
    "expenses-track-v2",
    "账户标识",
    "交易号",
    "日期",
    "收支",
    "金额（元）",
    "分类",
    "备注",
    "原单来源",
    "原单账户标识",
    "原单交易号",
];
const HEADER: [&str; 8] = [
    "expenses-track-v1",
    "账户标识",
    "交易号",
    "日期",
    "收支",
    "金额（元）",
    "分类",
    "备注",
];

impl Worker {
    pub fn export_csv(&self, path: PathBuf, filter: Filter) -> Result<Receiver<Result<usize>>> {
        self.with_ledger(move |db| {
            let (bytes, count) = db.encode_csv(filter)?;
            let mut file =
                File::create_new(&path).map_err(|_| "无法创建导出文件，请选择未占用的新文件名")?;
            if file
                .write_all(&bytes)
                .and_then(|_| file.sync_all())
                .is_err()
            {
                drop(file);
                let _ = std::fs::remove_file(path);
                return Err("导出写入失败，请检查磁盘空间和权限".into());
            }
            Ok(count)
        })
    }
}

// Always mark untrusted strings as text, even leading whitespace, quotes and long numeric IDs.
fn text(value: &str) -> String {
    format!("'{value}")
}
fn untext(value: &str) -> Result<String> {
    value
        .strip_prefix('\'')
        .map(str::to_owned)
        .ok_or_else(|| "导出文本标记缺失".into())
}

impl Ledger {
    fn encode_csv(&mut self, mut f: Filter) -> Result<(Vec<u8>, usize)> {
        let sql_error = |_: rusqlite::Error| "读取导出范围失败";
        let tx = self.0.transaction().map_err(sql_error)?;
        if let Some(offset) = f.month_offset {
            let (start, end) = month_range(&tx, offset).map_err(sql_error)?;
            f = Filter {
                start: Some(start),
                end: Some(end),
                ..Default::default()
            };
        }
        let start = f.start.as_deref().unwrap_or("0001-01-01");
        let end = f.end.as_deref().unwrap_or("9999-12-31");
        if !valid_day(start) || !valid_day(end) || start > end {
            return Err("导出日期范围无效".into());
        }
        let details = tx.prepare(&format!("SELECT 1 {FILTER_BASE} AND (e.merchant IS NOT NULL OR e.occurred_time IS NOT NULL) LIMIT 1")).map_err(sql_error)?.exists(params![start,end,f.kind_code(),f.category,f.keyword,f.imported,f.statement_format.map(|s|s.code()), f.merchant.as_deref()]).map_err(sql_error)?;
        let v2 = details
            || tx
                .prepare(&format!(
                    "SELECT 1 {FILTER_BASE} AND kind IN ('refund','transfer') LIMIT 1"
                ))
                .map_err(sql_error)?
                .exists(params![
                    start,
                    end,
                    f.kind_code(),
                    f.category,
                    f.keyword,
                    f.imported,
                    f.statement_format.map(|s| s.code()),
                    f.merchant.as_deref()
                ])
                .map_err(sql_error)?;
        let mut q = tx
            .prepare(&format!(
                "SELECT e.id,occurred_day,kind,amount_fen,coalesce(name,''),note,
             (SELECT account FROM import_rows WHERE entry_id=e.id),
             (SELECT external_id FROM import_rows WHERE entry_id=e.id),e.original_id,
(SELECT account FROM import_rows WHERE entry_id=e.original_id),
(SELECT external_id FROM import_rows WHERE entry_id=e.original_id),e.merchant,e.occurred_time
             {FILTER_BASE} ORDER BY occurred_day DESC,e.occurred_time DESC,e.id DESC"
            ))
            .map_err(sql_error)?;
        let rows = q
            .query_map(
                params![
                    start,
                    end,
                    f.kind_code(),
                    f.category,
                    f.keyword,
                    f.imported,
                    f.statement_format.map(|s| s.code()),
                    f.merchant.as_deref()
                ],
                |r| {
                    let id: String = r.get(0)?;
                    let account = r.get::<_, Option<String>>(6)?.unwrap_or_default();
                    let external = r.get::<_, Option<String>>(7)?.unwrap_or_default();
                    let (source, account, external) =
                        if account.is_empty() || external.is_empty() || account == LOCAL {
                            ("local", String::new(), id)
                        } else {
                            ("source", account, external)
                        };
                    let fen: i64 = r.get(3)?;
                    let parent = r.get::<_, Option<String>>(8)?;
                    let pa = r.get::<_, Option<String>>(9)?.unwrap_or_default();
                    let pi = r.get::<_, Option<String>>(10)?.unwrap_or_default();
                    let (ps, pa, pi) = match parent {
                        None => ("", String::new(), String::new()),
                        Some(id) if pa.is_empty() || pi.is_empty() || pa == LOCAL => {
                            ("local", String::new(), id)
                        }
                        Some(_) => ("source", pa, pi),
                    };
                    Ok([
                        source.to_owned(),
                        text(&account),
                        text(&external),
                        r.get(1)?,
                        match r.get::<_, String>(2)?.as_str() {
                            "income" => "收入",
                            "expense" => "支出",
                            "refund" => "退款",
                            "transfer" => "内部转账",
                            _ => return Err(rusqlite::Error::InvalidQuery),
                        }
                        .to_owned(),
                        format!("{}.{:02}", fen / 100, fen % 100),
                        text(&r.get::<_, String>(4)?),
                        text(&r.get::<_, String>(5)?),
                        ps.to_owned(),
                        text(&pa),
                        text(&pi),
                        text(&r.get::<_, Option<String>>(11)?.unwrap_or_default()),
                        text(&r.get::<_, Option<String>>(12)?.unwrap_or_default()),
                    ])
                },
            )
            .map_err(sql_error)?;
        let mut csv = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(vec![0xef, 0xbb, 0xbf]);
        let mut count = 0;
        let header = export_header(v2, details);
        csv.write_record(&header).map_err(|_| "导出表头失败")?;
        for row in rows {
            let row = row.map_err(sql_error)?;

            count += 1;
            if count >= MAX_ROWS || csv.get_ref().len() > MAX_BYTES {
                return Err("导出超过回导上限，请缩小范围".into());
            }
            csv.write_record(&row[..header.len()])
                .map_err(|_| "导出记录失败")?;
        }
        let bytes = csv.into_inner().map_err(|_| "导出编码失败")?;
        // Check byte/field limits including the BOM and text escapes before touching disk.
        decode_export(&bytes)?;
        Ok((bytes, count))
    }
}

// V2 optional column group: legacy readers reject the unfamiliar header rather than dropping details.
fn export_header(v2: bool, details: bool) -> Vec<&'static str> {
    let mut columns = if v2 { V2.to_vec() } else { HEADER.to_vec() };
    if details {
        columns.extend(["商户", "交易时间"]);
    }
    columns
}
pub fn decode_export(bytes: &[u8]) -> Result<Vec<Candidate>> {
    let mut rows = read_csv(bytes)?.into_iter();
    let header = rows.next().ok_or("缺少表头")?.fields;
    let details = header == export_header(true, true);
    let v2 = details || header == V2;
    if !v2 && header != HEADER {
        return Err("导出文件版本或表头错误".into());
    }
    rows.map(|row| {
        if row.fields.len() != header.len() {
            return Err("导出文件列数错误".into());
        }
        let (fields, merchant, occurred_time) = if details {
            let m = untext(&row.fields[11])?;
            let t = untext(&row.fields[12])?;
            if !m.is_empty()
                && (m.trim().is_empty()
                    || m.chars().count() > 200
                    || m.chars().any(char::is_control))
            {
                return Err("导出商户无效".into());
            }
            if !t.is_empty()
                && !(t.len() == 8
                    && t.as_bytes().iter().enumerate().all(|(i, b)| match i {
                        2 | 5 => *b == b':',
                        3 | 6 => matches!(b, b'0'..=b'5'),
                        _ => b.is_ascii_digit(),
                    })
                    && t.as_str() < "24:00:00")
            {
                return Err("导出交易时间无效".into());
            }
            (
                &row.fields[..11],
                (!m.is_empty()).then_some(m),
                (!t.is_empty()).then_some(t),
            )
        } else {
            (&row.fields[..], None, None)
        };
        let (base, tail) = fields.split_at(8);
        let [source, account, id, day, kind, amount, category, note] = base else {
            unreachable!()
        };
        let parent = if let [s, a, i] = tail {
            let a = untext(a)?;
            let i = untext(i)?;
            match s.as_str() {
                "" if a.is_empty() && i.is_empty() => None,
                "local" if a.is_empty() && !i.trim().is_empty() => Some((LOCAL.to_owned(), i)),
                "source" if !a.trim().is_empty() && a != LOCAL && !i.trim().is_empty() => {
                    Some((a, i))
                }
                _ => return Err("原单标识无效".into()),
            }
        } else {
            None
        };
        let account = untext(account)?;
        let external_id = untext(id)?;
        let account = match source.as_str() {
            "local" if account.is_empty() => LOCAL.into(),
            "source" if !account.trim().is_empty() && account != LOCAL => account,
            _ => return Err("导出记录来源无效".into()),
        };
        if external_id.trim().is_empty() || !valid_day(day) {
            return Err("导出记录编号或日期无效".into());
        }
        let category = untext(category)?;
        if parent
            .as_ref()
            .is_some_and(|(a, i)| a == &account && i == &external_id)
        {
            return Err("退款不能关联自身".into());
        }
        let (income, event) = match kind.as_str() {
            "收入" if parent.is_none() => (true, None),
            "支出" if parent.is_none() => (false, None),
            "退款" if v2 && !category.trim().is_empty() => {
                (false, Some(ImportEvent::Refund(parent)))
            }
            "内部转账" if v2 && parent.is_none() && category.is_empty() => {
                (false, Some(ImportEvent::Transfer))
            }
            _ => return Err("导出记录类型或关联无效".into()),
        };
        Ok(Candidate {
            manual_only: false,
            event,
            line: row.line,
            account,
            external_id,
            state: Outcome::Ready(Entry {
                merchant,
                occurred_time,
                day: day.clone(),
                income,
                fen: Money::parse_yuan(amount)?.fen(),
                category,
                note: untext(note)?,
            }),
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::super::{Batch, Posting, Status};
    use super::*;

    fn fixture(fen: i64, day: &str) -> Entry {
        Entry {
            merchant: None,
            occurred_time: None,
            income: false,
            day: day.into(),
            category: "交通".into(),
            fen,
            note: " \t=1+2,\"\r\n'原文".into(),
        }
    }

    #[test]
    fn event_csv_cross_ledger() {
        roundtrip(false);
    }
    #[test]
    fn detailed_events_cross_ledger() {
        roundtrip(true);
    }
    fn roundtrip(details: bool) {
        use super::super::Special;
        let a = super::super::tests::temp();
        let b = super::super::tests::temp();
        let mut src = Ledger::open(&a).unwrap();
        let mut dst = Ledger::open(&b).unwrap();
        let mut e = fixture(100, "2026-01-01");
        e.income = false;
        e.category = "餐饮".into();
        if details {
            e.merchant = Some("=茶,馆🍵".into());
            e.occurred_time = Some("23:59:59".into());
        }
        src.save("p", &e).unwrap();
        e.merchant = None;
        e.occurred_time = None;
        e.fen = 30;
        src.save_event("r", &e, Some(&Special::Refund(Some("p".into()))))
            .unwrap();
        src.save_event("t", &e, Some(&Special::Transfer)).unwrap();
        src.save_event("u", &e, Some(&Special::Refund(None)))
            .unwrap();
        e.income = true;
        e.category = "工资".into();
        src.save("i", &e).unwrap();
        let (data, n) = src.encode_csv(Filter::default()).unwrap();
        assert_eq!(n, 5);
        use super::super::ExactKind::*;
        for (kind, ids, net) in [
            (Expense, vec!["p"], 100),
            (Refund, vec!["r", "u"], -60),
            (Transfer, vec!["t"], 0),
        ] {
            let f = Filter {
                exact_kind: Some(kind),
                ..Default::default()
            };
            let m = src.search(&f).unwrap();
            assert_eq!((m.count, m.expense), (ids.len(), net));
            let (bytes, count) = src.encode_csv(f).unwrap();
            assert_eq!(count, ids.len());
            let mut actual: Vec<_> = decode_export(&bytes)
                .unwrap()
                .into_iter()
                .map(|r| r.external_id)
                .collect();
            actual.sort();
            assert_eq!(actual, ids);
        }
        let s = String::from_utf8(data.clone()).unwrap();
        assert!(s.contains("expenses-track-v2"));
        assert_eq!(s.contains("商户,交易时间"), details);
        if details {
            assert!(s.contains("'=茶,馆🍵"));
            assert!(decode_export(s.replace("23:59:59", "24:00:00").as_bytes()).is_err());
        }
        assert!(
            decode_export(
                s.replace("local,', 'p", "broken")
                    .replace("local,','p", "broken,','p")
                    .as_bytes()
            )
            .is_err()
        );
        let p = dst.preview(decode_export(&data).unwrap()).unwrap();
        assert_eq!(
            (
                p.totals().count,
                p.totals().expense,
                p.totals().income,
                p.totals().refunds,
                p.totals().transfers
            ),
            (5, 40, 30, 60, 30)
        );
        dst.post_batch(&p.batch().unwrap()).unwrap();
        drop(dst);
        let mut dst = Ledger::open(&b).unwrap();
        assert_eq!(dst.encode_csv(Filter::default()).unwrap().0, data);
        assert!(
            dst.preview(decode_export(&data).unwrap())
                .unwrap()
                .items
                .iter()
                .all(|i| i.status == Status::Existing)
        );
        drop(src);
        drop(dst);
        std::fs::remove_file(a).unwrap();
        std::fs::remove_file(b).unwrap();
    }
    #[test]
    fn cross_month_details_match_order_totals_and_csv() {
        use super::super::Special;
        let path = super::super::tests::temp();
        let mut db = Ledger::open(&path).unwrap();
        let jan = "2026-01-31";
        let feb = "2026-02-01";
        let mut e = fixture(10000, jan);
        e.category = "餐饮".into();
        e.merchant = Some("面馆".into());
        e.note.clear();
        e.occurred_time = Some("23:59:59".into());
        db.save("parent", &e).unwrap();
        e.day = feb.into();
        e.fen = 2000;
        e.occurred_time = Some("00:00:00".into());
        db.save_event("refund", &e, Some(&Special::Refund(Some("parent".into()))))
            .unwrap();
        e.fen = 1;
        e.merchant = None;
        e.note = "面馆红包".into();
        for n in 0..30 {
            db.save(&format!("x{n:02}"), &e).unwrap();
        }
        e.occurred_time = None;
        db.save("unknown", &e).unwrap();
        e.day = "2026-02-02".into();
        db.save("outside", &e).unwrap();
        e.day = feb.into();
        e.note = "无关".into();
        db.save("other", &e).unwrap();
        drop(db);
        let mut db = Ledger::open(&path).unwrap();
        let mut f = Filter {
            start: Some(jan.into()),
            end: Some(feb.into()),
            category: Some("餐饮".into()),
            keyword: "面馆".into(),
            imported: Some(false),
            ..Default::default()
        };
        let mut exact = f.clone();
        exact.keyword.clear();
        exact.merchant = Some("面馆".into());
        assert_eq!(db.search(&exact).unwrap().expense, 8000);
        exact.merchant = Some("面".into());
        assert_eq!(db.search(&exact).unwrap().count, 0);
        exact.merchant = Some(String::new());
        assert_eq!(db.search(&exact).unwrap().count, 32);
        let first = db.search(&f).unwrap();
        assert_eq!(
            (
                first.count,
                first.expense,
                first.refunds,
                first.gross_expense
            ),
            (33, 8031, 2000, 10031)
        );
        assert_eq!(first.daily[jan], 10000);
        assert_eq!(first.daily[feb], -1969);
        assert_eq!(first.categories["餐饮"], 8031);
        let mut expected: Vec<String> = (0..30).rev().map(|n| format!("x{n:02}")).collect();
        expected.extend(["refund".into(), "unknown".into(), "parent".into()]);
        f.page = 1;
        let last = db.search(&f).unwrap();
        assert_eq!(last.expense, 8031);
        let listed: Vec<_> = first
            .rows
            .iter()
            .chain(&last.rows)
            .map(|row| row.id.clone())
            .collect();
        assert_eq!(listed, expected);
        let (bytes, count) = db.encode_csv(f.clone()).unwrap();
        assert_eq!(count, 33);
        let ids: Vec<_> = decode_export(&bytes)
            .unwrap()
            .into_iter()
            .map(|r| r.external_id)
            .collect();
        assert_eq!(ids, expected);
        f.start = Some(feb.into());
        let single = db.search(&f).unwrap();
        assert_eq!((single.count, single.expense), (32, -1969));
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn mixed_formats_survive_reopen_and_export_exact_rows() {
        use crate::import::StatementFormat::*;
        let path = super::super::tests::temp();
        let mut db = super::Ledger::open(&path).unwrap();
        for (i, format) in [
            Some(Wechat),
            Some(Alipay),
            Some(Ledger),
            Some(ExportV1),
            Some(ExportV2),
            None,
        ]
        .into_iter()
        .enumerate()
        {
            db.post_batch(&Batch {
                id: format!("mixed-{i}"),
                format,
                file_digest: Some([i as u8; 32]),
                revision: db.revision().unwrap(),
                rows: (1..=31)
                    .map(|n| Posting {
                        source_category: None,
                        event: None,
                        line: n,
                        account: "wechat:pay".into(),
                        external_id: format!("id-{i}-{n}"),
                        action: Ok(fixture(100 * (i as i64 + 1) + n, "2024-02-29")),
                    })
                    .collect(),
            })
            .unwrap();
        }
        drop(db);
        let mut db = super::Ledger::open(&path).unwrap();
        for (i, format) in [Wechat, Alipay, Ledger, ExportV1, ExportV2]
            .into_iter()
            .enumerate()
        {
            let f = Filter {
                statement_format: Some(format),
                imported: Some(true),
                page: 1,
                ..Default::default()
            };
            let m = db.search(&f).unwrap();
            assert_eq!(
                m.rows[0].source_label,
                ["微信支付", "支付宝", "账本流水 V1", "回导 V1", "回导 V2"][i]
            );
            assert_eq!(m.rows[0].category_net, Some(m.expense));
            let expected: Vec<i64> = (1..=31).map(|n| 100 * (i as i64 + 1) + n).collect();
            assert_eq!(
                (m.count, m.rows.len(), m.expense),
                (31, 1, expected.iter().copied().map(i128::from).sum())
            );
            let (csv, count) = db.encode_csv(f).unwrap();
            assert_eq!(count, 31);
            let mut actual: Vec<_> = decode_export(&csv)
                .unwrap()
                .into_iter()
                .map(|row| match row.state {
                    Outcome::Ready(e) => e.fen,
                    _ => panic!(),
                })
                .collect();
            actual.sort_unstable();
            assert_eq!(actual, expected);
        }
        assert_eq!(
            db.search(&Filter {
                imported: Some(true),
                ..Default::default()
            })
            .unwrap()
            .count,
            186
        );
        let all = db
            .search(&Filter {
                imported: Some(true),
                page: 1,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            all.source_counts,
            std::collections::BTreeMap::from([
                ("微信支付", 31),
                ("支付宝", 31),
                ("模板与回导", 93),
                ("未知格式", 31)
            ])
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn inclusive_unpaged_export_merges_platform_and_local_identities() {
        let a = super::super::tests::temp();
        let b = super::super::tests::temp();
        let mut source = Ledger::open(&a).unwrap();
        let mut target = Ledger::open(&b).unwrap();
        for i in 1..=31 {
            source
                .save(&format!("manual-{i}"), &fixture(i, "2024-02-01"))
                .unwrap();
        }
        source.save("outside", &fixture(40, "2024-03-01")).unwrap();
        source
            .post_batch(&Batch {
                id: "batch".into(),
                format: Some(crate::import::StatementFormat::Wechat),
                file_digest: None,
                revision: source.revision().unwrap(),
                rows: vec![Posting {
                    source_category: None,
                    event: None,
                    line: 1,
                    account: "@source".into(),
                    external_id: "+000123".into(),
                    action: Ok(fixture(i64::MAX, "2024-02-29")),
                }],
            })
            .unwrap();
        let filter = Filter {
            start: Some("2024-02-01".into()),
            end: Some("2024-02-29".into()),
            page: 3,
            ..Default::default()
        };
        let mut platform = filter.clone();
        platform.statement_format = Some(crate::import::StatementFormat::Wechat);
        let matched = source.search(&platform).unwrap();
        assert_eq!(
            (matched.count, matched.expense, matched.rows.len()),
            (1, i128::from(i64::MAX), 1)
        );
        assert_eq!(source.encode_csv(platform.clone()).unwrap().1, 1);
        platform.statement_format = Some(crate::import::StatementFormat::Alipay);
        assert_eq!(source.search(&platform).unwrap().count, 0);
        for (imported, expected) in [
            (false, (1..=31).collect::<Vec<i64>>()),
            (true, vec![i64::MAX]),
        ] {
            let mut scoped = filter.clone();
            scoped.imported = Some(imported);
            scoped.page = 0;
            let matches = source.search(&scoped).unwrap();
            assert_eq!(matches.count as usize, expected.len());
            assert_eq!(
                matches.expense,
                expected.iter().copied().map(i128::from).sum::<i128>()
            );
            assert_eq!(matches.rows.len(), expected.len().min(30));
            scoped.page = 1;
            let last = source.search(&scoped).unwrap();
            assert_eq!(last.page, if imported { 0 } else { 1 });
            assert_eq!(last.rows.len(), 1);
            let (csv, n) = source.encode_csv(scoped).unwrap();
            assert_eq!(n as usize, expected.len());
            let mut amounts = decode_export(&csv)
                .unwrap()
                .into_iter()
                .map(|row| match row.state {
                    Outcome::Ready(e) => e.fen,
                    _ => panic!("导出的来源筛选结果无法回读"),
                })
                .collect::<Vec<_>>();
            amounts.sort_unstable();
            assert_eq!(amounts, expected);
        }
        let (bytes, count) = source.encode_csv(filter).unwrap();
        assert_eq!(count, 32);
        assert!(bytes.starts_with(b"\xef\xbb\xbfexpenses-track-v1,"));
        let raw = read_csv(&bytes[..]).unwrap();
        assert_eq!(raw[1].fields[1], "'@source");
        assert_eq!(raw[1].fields[2], "'+000123");
        assert!(raw[1].fields[7].starts_with("' \t="));
        let load = || decode_export(&bytes).unwrap();
        let existing = |db: &mut Ledger| {
            let p = db.preview(load()).unwrap();
            assert!(p.items.iter().all(|i| i.status == Status::Existing));
            assert!(p.batch().is_err());
        };
        existing(&mut source);
        let p = target.preview(load()).unwrap();
        assert_eq!(p.totals().count, 32);
        target.post_batch(&p.batch().unwrap()).unwrap();
        existing(&mut target);
        let (again, _) = target.encode_csv(Filter::default()).unwrap();
        assert_eq!(again, bytes);
        let mut modified = load();
        for row in &mut modified {
            if let Outcome::Ready(e) = &mut row.state {
                e.fen = 500;
            }
        }
        let mut conflict = target.preview(modified).unwrap();
        assert!(conflict.items.iter().all(|i| i.status == Status::Conflict));
        assert!(conflict.choose(0, true).is_err());
        assert_eq!(target.encode_csv(Filter::default()).unwrap().0, bytes);
        drop((source, target));
        for path in [a, b] {
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn no_overwrite_and_unavailable_categories_need_review() {
        let path = super::super::tests::temp();
        let file = path.with_extension("csv");
        let w = Worker::start(path.clone()).unwrap();
        let export = || {
            w.export_csv(file.clone(), Filter::default())
                .unwrap()
                .recv()
                .unwrap()
        };
        assert_eq!(export().unwrap(), 0);
        assert!(export().is_err());
        assert!(
            decode_export(&std::fs::read(&file).unwrap())
                .unwrap()
                .is_empty()
        );
        w.shutdown().unwrap();
        let mut db = Ledger::open(&path).unwrap();
        db.save("one", &fixture(1, "2024-02-01")).unwrap();
        let (data, _) = db.encode_csv(Filter::default()).unwrap();
        db.0.execute("UPDATE categories SET active=0 WHERE name='交通'", [])
            .unwrap();
        let mut rows = decode_export(&data).unwrap();
        rows[0].external_id = "another".into();
        let mut preview = db.preview(rows).unwrap();
        assert_eq!(preview.items[0].status, Status::Review);
        assert!(preview.choose(0, true).is_err());
        drop(db);
        for p in [file, path.with_extension("lock"), path] {
            std::fs::remove_file(p).unwrap();
        }
    }
}
