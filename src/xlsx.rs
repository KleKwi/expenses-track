use super::read_limited;
use std::io::{self, Cursor, Read};
use zip::ZipArchive;
const EXPANDED: u64 = 32 * 1024 * 1024;
const PARTS: usize = 512;

/// Check the package before passing the same immutable bytes to the workbook reader.
/// This does not validate sheet contents or authorize posting.
pub fn check_xlsx(reader: impl Read) -> Result<Vec<u8>, &'static str> {
    let bytes = read_limited(reader)?;
    inspect(&bytes, EXPANDED, PARTS)?;
    Ok(bytes)
}
fn inspect(bytes: &[u8], mut remaining: u64, parts: usize) -> Result<(), &'static str> {
    const INVALID: &str = "工作簿损坏、加密或格式不受支持，请重新导出 XLSX";
    const LARGE: &str = "工作簿展开后超过 32 MiB";
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err(INVALID);
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| INVALID)?;
    if archive.len() > parts {
        return Err("工作簿内部文件超过 512 个");
    }
    let mut names = std::collections::HashSet::new();
    let mut sheet = false;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|_| INVALID)?;
        let name = file.name().map_err(|_| INVALID)?;
        let name = name.as_ref();
        if file.enclosed_name().is_none()
            || name.contains('\\')
            || name.split('/').any(|p| matches!(p, "." | ".."))
            || !names.insert(name.to_owned())
        {
            return Err(INVALID);
        }
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".bin")
            || lower.starts_with("xl/externallinks/")
            || lower.starts_with("xl/macrosheets/")
            || lower.starts_with("xl/embeddings/")
        {
            return Err("请导出无宏、无嵌入对象及外部工作簿引用的 XLSX");
        }
        sheet |= name.starts_with("xl/worksheets/") && name.ends_with(".xml");
        let expected = file.size();
        if expected > remaining {
            return Err(LARGE);
        }
        // Consume through EOF for CRC validation; never trust the declared uncompressed size.
        let actual = io::copy(&mut file.by_ref().take(remaining + 1), &mut io::sink())
            .map_err(|_| INVALID)?;
        remaining = remaining.checked_sub(actual).ok_or(LARGE)?;
        if actual != expected {
            return Err(INVALID);
        }
    }
    if !sheet
        || ![
            "[Content_Types].xml",
            "_rels/.rels",
            "xl/workbook.xml",
            "xl/_rels/workbook.xml.rels",
        ]
        .iter()
        .all(|name| names.contains(*name))
    {
        return Err(INVALID);
    }
    Ok(())
}
use super::{MAX_COLUMNS, MAX_FIELD, MAX_ROWS, SourceRow};
use calamine::{DataRef, Reader, Xlsx};

const FIELD_ERROR: &str = "单元格无效或超过 8192 字节";

pub fn read_xlsx(reader: impl Read) -> Result<Vec<SourceRow>, &'static str> {
    const INVALID: &str = "工作表无法解析，请重新导出 XLSX";
    let bytes = check_xlsx(reader)?;
    let mut book = Xlsx::new(Cursor::new(bytes.as_slice())).map_err(|_| INVALID)?;
    let mut wechat = false;
    let mut decimals = None;
    let names = book.sheet_names();
    let [name] = names.as_slice() else {
        return Err("请仅保留一个账单工作表");
    };
    let mut cells = book.worksheet_cells_reader(name).map_err(|_| INVALID)?;
    let mut rows: Vec<SourceRow> = Vec::new();
    let mut previous = None;
    let mut budget = EXPANDED as usize;
    while let Some(cell) = cells
        .next_cell_with_formula_metadata()
        .map_err(|_| INVALID)?
    {
        let line = cell.pos.0 as usize + 1;
        let col = cell.pos.1 as usize;
        if line > MAX_ROWS || col >= MAX_COLUMNS {
            return Err("工作表超过 50000 行或 64 列");
        }
        if previous.is_some_and(|p| p >= cell.pos) {
            return Err("单元格重复或顺序异常");
        }
        previous = Some(cell.pos);
        if cell.formula.is_some() {
            return Err("请将公式转换为固定值后重新导入");
        }
        if !wechat && rows.last().is_some_and(|r| r.line != line) && wechat_header(&rows) {
            wechat = true;
        }
        let value = match cell.value {
            DataRef::Int(_) | DataRef::Float(_) if wechat && col == 5 => {
                if decimals.is_none() {
                    decimals = Some(amounts(&bytes)?);
                }
                decimals
                    .as_mut()
                    .and_then(|map| map.remove(&line))
                    .ok_or(INVALID)?
            }
            DataRef::Int(_) | DataRef::Float(_) if wechat && col == 8 => {
                return Err("请保留微信交易单号的原始文本格式");
            }
            DataRef::Empty => continue,
            DataRef::String(s) | DataRef::DateTimeIso(s) => s,
            DataRef::SharedString(s) if s.len() > MAX_FIELD => return Err(FIELD_ERROR),
            DataRef::SharedString(s) => s.to_owned(),
            DataRef::Int(n) => n.to_string(),
            DataRef::Float(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{n:.0}"),
            DataRef::DateTime(d) if d.is_datetime() => {
                let (y, m, d, h, min, s, _) = d.to_ymd_hms_milli();
                format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}")
            }
            _ => return Err("存在无法精确读取的单元格，请将金额和交易号以文本格式导出"),
        };
        if value.len() > MAX_FIELD || value.contains('\0') {
            return Err(FIELD_ERROR);
        }
        budget = budget
            .checked_sub(value.len())
            .ok_or("工作表文本总量超过 32 MiB")?;
        if rows.last().is_none_or(|r| r.line != line) {
            rows.push(SourceRow {
                line,
                fields: Vec::new(),
            });
        }
        let fields = &mut rows.last_mut().unwrap().fields;
        fields.resize(col, String::new());
        fields.push(value);
    }
    if !rows.iter().any(|r| r.fields.len() > 1) {
        return Err("未找到工作表数据");
    }
    Ok(rows)
}

const WECHAT_HEADER: [&str; 11] = [
    "交易时间",
    "交易类型",
    "交易对方",
    "商品",
    "收/支",
    "金额(元)",
    "支付方式",
    "当前状态",
    "交易单号",
    "商户单号",
    "备注",
];

fn wechat_header(rows: &[SourceRow]) -> bool {
    rows.first()
        .is_some_and(|r| r.line == 1 && r.fields == ["微信支付账单明细"])
        && rows
            .last()
            .is_some_and(|r| r.line <= 32 && r.fields == WECHAT_HEADER)
}

// Calamine exposes numeric cells as f64. Re-read the original decimal tokens
// from the same checked package, never deriving cents from binary floats.
fn amounts(bytes: &[u8]) -> Result<std::collections::HashMap<usize, String>, &'static str> {
    use quick_xml::{Reader, events::Event};
    const BAD: &str = "无法精确读取微信金额，请重新导出原始工作簿";
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| BAD)?;
    let mut index = None;
    for i in 0..zip.len() {
        let file = zip.by_index(i).map_err(|_| BAD)?;
        let name = file.name().map_err(|_| BAD)?;
        let name = name.as_ref();
        if name.starts_with("xl/worksheets/")
            && name.ends_with(".xml")
            && index.replace(i).is_some()
        {
            return Err(BAD);
        }
    }
    let sheet = zip.by_index(index.ok_or(BAD)?).map_err(|_| BAD)?;
    let mut xml = Reader::from_reader(io::BufReader::new(sheet.take(EXPANDED)));
    let mut buf = Vec::new();
    let mut result = std::collections::HashMap::new();
    let mut line = None;
    let mut in_value = false;
    loop {
        match xml.read_event_into(&mut buf).map_err(|_| BAD)? {
            Event::Start(c) if c.local_name().as_ref() == "c" => {
                if line.is_some() {
                    return Err(BAD);
                }
                let addr = c.try_get_attribute("r").map_err(|_| BAD)?.ok_or(BAD)?;
                let addr = addr.value.as_ref();
                if let Some(row) = addr
                    .strip_prefix('F')
                    .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
                {
                    let n = row.parse::<usize>().map_err(|_| BAD)?;
                    if n > MAX_ROWS {
                        return Err(BAD);
                    }
                    line = Some(n);
                }
            }
            Event::Start(v) if v.local_name().as_ref() == "v" => in_value = true,
            Event::Text(text) if in_value && line.is_some() => {
                let value = text.as_ref();
                if value.len() > MAX_FIELD
                    || result.insert(line.ok_or(BAD)?, value.to_owned()).is_some()
                {
                    return Err(BAD);
                }
            }
            Event::End(e) if e.local_name().as_ref() == "v" => in_value = false,
            Event::End(e) if e.local_name().as_ref() == "c" => line = None,
            Event::Eof => break,
            _ if in_value && line.is_some() => return Err(BAD),
            _ => {}
        }
        buf.clear();
    }
    Ok(result)
}

pub fn decode(bytes: &[u8]) -> Result<Vec<super::Candidate>, String> {
    decode_statement(bytes).map(|(_, rows)| rows)
}
pub(super) fn decode_statement(
    bytes: &[u8],
) -> Result<(super::StatementFormat, Vec<super::Candidate>), String> {
    let mut rows = read_xlsx(bytes)?;
    if rows[0].fields.first().is_some_and(|s| s == "账本流水-v1") {
        return Ok((super::StatementFormat::Ledger, super::ledger_v1(&rows)?));
    }
    let index = rows
        .iter()
        .position(|r| r.fields == WECHAT_HEADER)
        .filter(|&i| wechat_header(&rows[..=i]))
        .ok_or("请使用微信支付原始 XLSX 或账本流水-v1 模板")?;
    let data = &mut rows[index + 1..];
    // XLSX writers can omit blank trailing merchant order numbers and notes.
    for row in data.iter_mut() {
        if matches!(row.fields.len(), 9 | 10) {
            row.fields.resize(WECHAT_HEADER.len(), String::new());
        }
    }
    if data.is_empty() {
        return Err("没有交易记录".into());
    }
    Ok((
        super::StatementFormat::Wechat,
        data.iter()
            .map(|row| {
                let id = row.fields.get(8).map_or("", |s| s.trim());
                let refund = row.fields.len() == 11
                    && matches!(
                        (
                            row.fields[1].trim(),
                            row.fields[4].trim(),
                            row.fields[7].trim()
                        ),
                        (
                            "退款" | "商户消费退款" | "商户消费-退款",
                            "收入" | "不计收支" | "其他",
                            "退款成功" | "已退款" | "已存入零钱"
                        )
                    );
                let transfer = row.fields.len() == 11
                    && matches!(
                        (
                            row.fields[1].trim(),
                            row.fields[4].trim(),
                            row.fields[7].trim()
                        ),
                        ("零钱充值", "其他" | "不计收支", "充值成功")
                            | ("零钱提现", "其他" | "不计收支", "提现成功")
                    );
                let mut state = classify(&row.fields, id, refund || transfer);
                if transfer && let super::Outcome::Ready(e) = &mut state {
                    e.category.clear();
                }
                let group_income = row
                    .fields
                    .get(1)
                    .is_some_and(|kind| kind.trim() == "群收款");
                let manual_only = (refund || transfer || group_income)
                    && matches!(state, super::Outcome::Ready(_));
                super::Candidate {
                    manual_only,
                    event: (manual_only && !group_income).then_some(if transfer {
                        crate::storage::ImportEvent::Transfer
                    } else {
                        crate::storage::ImportEvent::Refund(None)
                    }),
                    line: row.line,
                    // The export identifies the user by mutable nickname only.
                    account: "wechat:pay".into(),
                    external_id: id.into(),
                    state,
                }
            })
            .collect(),
    ))
}

fn classify(fields: &[String], id: &str, special: bool) -> super::Outcome {
    use super::Outcome::*;
    let [
        time,
        kind,
        party,
        product,
        direction,
        amount,
        _,
        status,
        _,
        _,
        memo,
    ] = fields
    else {
        return Invalid("微信明细列数不是 11");
    };
    if matches!(status.trim(), "已关闭" | "交易关闭" | "支付失败") {
        return Skipped("交易未成功");
    }
    let income = match (kind.trim(), direction.trim(), status.trim()) {
        ("商户消费" | "扫二维码付款", "支出", "支付成功") => false,
        ("群收款", "收入", "已存入零钱") => true,
        ("二维码收款", "收入", "已收钱" | "已存入零钱") => true,
        _ if special => false,
        _ => return Review("微信交易类型、方向或状态需核对"),
    };
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Review("微信交易号缺失或异常");
    }
    let Some((day, clock)) = time.trim().split_once(' ') else {
        return Invalid("微信交易时间无效");
    };
    if !super::valid_day(day) || !valid_clock(clock) {
        return Invalid("微信交易时间无效");
    }
    let value = amount.trim();
    let fen =
        match crate::money::Money::parse_yuan(value.strip_prefix(['¥', '￥']).unwrap_or(value)) {
            Ok(money) => money.fen(),
            Err(e) => return Invalid(e),
        };
    let note = [party, product, memo]
        .into_iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && *s != "/")
        .collect::<Vec<_>>()
        .join(" · ");
    if note.chars().count() > 200 || note.chars().any(char::is_control) {
        return Review("微信备注过长或含控制字符");
    }
    Ready(crate::storage::Entry {
        merchant: match party.trim() {
            "" | "/" => None,
            s => Some(s.to_owned()),
        },
        occurred_time: Some(clock.to_owned()),
        income,
        day: day.into(),
        fen,
        category: "未分类".into(),
        note,
    })
}

fn valid_clock(clock: &str) -> bool {
    let mut parts = clock.split(':');
    [24, 60, 60].into_iter().all(|bound| {
        parts.next().is_some_and(|s| {
            s.len() == 2
                && s.bytes().all(|b| b.is_ascii_digit())
                && s.parse::<u8>().is_ok_and(|v| v < bound)
        })
    }) && parts.next().is_none()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::read_xlsx;
    fn workbook(cell: &str) -> Vec<u8> {
        sheet_package(&format!(
            r#"<row r="3"><c r="A3" t="inlineStr"><is><t>001</t></is></c>{cell}</row>"#
        ))
    }
    fn sheet_package(rows: &str) -> Vec<u8> {
        sheet_with_strings(rows, None)
    }
    fn sheet_with_strings(rows: &str, strings: Option<&str>) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let sheet = format!("<worksheet><sheetData>{rows}</sheetData></worksheet>");
        for (path, xml) in [
            ("[Content_Types].xml", "<Types/>"),
            (
                "_rels/.rels",
                r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
            ),
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="账单" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            ("xl/worksheets/sheet1.xml", sheet.as_str()),
        ].into_iter().chain(strings.map(|xml| ("xl/sharedStrings.xml", xml))) {
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }
    fn wechat(amount: &str, kind: &str, status: &str) -> Vec<u8> {
        directed(amount, kind, status, "支出")
    }
    fn directed(amount: &str, kind: &str, status: &str, direction: &str) -> Vec<u8> {
        wallet_sheet(&[(amount, kind, status, direction, "000012345678901234567890")])
    }
    pub(crate) fn wallet_sheet(rows: &[(&str, &str, &str, &str, &str)]) -> Vec<u8> {
        wallet_sheet_widths(rows, &[])
    }
    fn wallet_sheet_widths(rows: &[(&str, &str, &str, &str, &str)], widths: &[usize]) -> Vec<u8> {
        fn row(line: usize, values: &[&str], amount: Option<&str>) -> String {
            let mut xml = format!(r#"<row r="{line}">"#);
            for (i, v) in values.iter().enumerate() {
                let col = (b'A' + i as u8) as char;
                if let Some(n) = amount.filter(|_| i == 5) {
                    xml.push_str(&format!(r#"<c r="F{line}"><v>{n}</v></c>"#));
                } else {
                    xml.push_str(&format!(
                        r#"<c r="{col}{line}" t="inlineStr"><is><t>{v}</t></is></c>"#
                    ));
                }
            }
            xml + "</row>"
        }
        let mut xml = row(1, &["微信支付账单明细"], None) + &row(18, &WECHAT_HEADER, None);
        for (i, &(amount, kind, status, direction, id)) in rows.iter().enumerate() {
            let data = [
                "2026-12-01 11:11:11",
                kind,
                "店铺",
                "早餐",
                direction,
                "",
                "零钱",
                status,
                id,
                "商户号",
                "/",
            ];
            let width = widths.get(i).copied().unwrap_or(data.len());
            xml.push_str(&row(19 + i, &data[..width], Some(amount)));
        }
        sheet_package(&xml)
    }

    #[test]
    fn wechat_sparse_optional_tail() {
        use super::super::Outcome;
        let data = wallet_sheet_widths(
            &[
                ("12.34", "商户消费", "支付成功", "支出", "001370"),
                ("2.01", "商户消费退款", "退款成功", "收入", "001371"),
                ("12.34", "商户消费", "支付成功", "支出", ""),
            ],
            &[9, 10, 8],
        );
        let rows = decode(&data).unwrap();
        assert_eq!(rows.len(), 3);
        assert!(matches!(&rows[0].state,Outcome::Ready(e) if e.fen==1234));
        assert!(rows[1].manual_only && rows[1].event.is_some());
        assert!(!matches!(rows[2].state, Outcome::Ready(_)));
    }
    #[test]
    fn group_receipts_are_opt_in_income() {
        use super::super::Outcome;
        let c = decode(&directed("8.90", "群收款", "已存入零钱", "收入"))
            .unwrap()
            .remove(0);
        assert!(c.manual_only && c.event.is_none());
        assert!(matches!(c.state,Outcome::Ready(e) if e.income && e.fen==890));
        let c = decode(&directed("8.90", "群收款", "未到账", "收入"))
            .unwrap()
            .remove(0);
        assert!(!c.manual_only && matches!(c.state, Outcome::Review(_)));
    }
    #[test]
    fn wallet_movements_need_owner_confirmation() {
        use super::super::Outcome;
        for (kind, status) in [("零钱充值", "充值成功"), ("零钱提现", "提现成功")] {
            let c = decode(&directed("10.00", kind, status, "其他"))
                .unwrap()
                .remove(0);
            assert!(c.manual_only && c.event == Some(crate::storage::ImportEvent::Transfer));
            assert!(matches!(c.state,Outcome::Ready(e) if e.category.is_empty() && e.fen==1000));
        }
        for (kind, status) in [
            ("转账", "已收钱"),
            ("零钱提现", "处理中"),
            ("零钱充值", "提现成功"),
        ] {
            let c = decode(&directed("10.00", kind, status, "其他"))
                .unwrap()
                .remove(0);
            assert!(c.event.is_none() && matches!(c.state, Outcome::Review(_)));
        }
    }
    #[test]
    fn separate_refund_requires_review_not_original_charge() {
        use super::super::Outcome;
        for (kind, status, direction) in [
            ("商户消费退款", "退款成功", "收入"),
            ("退款", "已存入零钱", "其他"),
            ("商户消费-退款", "已退款", "不计收支"),
        ] {
            let c = decode(&directed("1.23", kind, status, direction))
                .unwrap()
                .remove(0);
            assert!(c.manual_only);
            assert_eq!(c.event, Some(crate::storage::ImportEvent::Refund(None)));
            assert!(matches!(c.state,Outcome::Ready(e) if !e.income && e.fen==123));
        }
        for (kind, status, direction) in [
            ("商户消费", "已退款", "支出"),
            ("退款", "退款成功", "支出"),
            ("退款", "处理中", "收入"),
        ] {
            let c = decode(&directed("1.23", kind, status, direction))
                .unwrap()
                .remove(0);
            assert!(!c.manual_only && c.event.is_none() && matches!(c.state, Outcome::Review(_)));
        }
        let c = decode(&directed("1.234", "退款", "退款成功", "收入"))
            .unwrap()
            .remove(0);
        assert!(c.event.is_none() && matches!(c.state, Outcome::Invalid(_)));
    }
    #[test]
    fn original_wechat_numeric_amount_and_text_id() {
        let rows = decode(&wechat("12.30", "商户消费", "支付成功")).unwrap();
        assert_eq!(rows[0].line, 19);
        assert_eq!(rows[0].account, "wechat:pay");
        assert_eq!(rows[0].external_id, "000012345678901234567890");
        assert!(
            matches!(&rows[0].state,super::super::Outcome::Ready(e) if e.fen==1230 && !e.income && e.day=="2026-12-01" && e.note=="店铺 · 早餐" && e.merchant.as_deref()==Some("店铺") && e.occurred_time.as_deref()==Some("11:11:11"))
        );
    }

    #[test]
    fn original_wechat_never_rounds_or_posts_special_rows() {
        use super::super::Outcome;
        for amount in ["1.001", "1.00000000000000001", "1e1"] {
            assert!(matches!(
                decode(&wechat(amount, "商户消费", "支付成功")).unwrap()[0].state,
                Outcome::Invalid(_)
            ));
        }
        for (kind, status) in [
            ("商户消费", "已退款"),
            ("转账", "支付成功"),
            ("群收款", "已存入零钱"),
        ] {
            assert!(matches!(
                decode(&wechat("10.00", kind, status)).unwrap()[0].state,
                Outcome::Review(_)
            ));
        }
    }

    #[test]
    fn field_limit_matches_for_inline_and_shared_text() {
        for extra in [0, 1] {
            let text = "中".repeat(2730) + &"x".repeat(2 + extra);
            assert_eq!(text.len(), MAX_FIELD + extra);
            let shared = sheet_with_strings(
                r#"<row r="1"><c r="B1" t="s"><v>0</v></c></row>"#,
                Some(&format!("<sst><si><t>{text}</t></si></sst>")),
            );
            let inline = sheet_package(&format!(
                r#"<row r="1"><c r="B1" t="inlineStr"><is><t>{text}</t></is></c></row>"#
            ));
            for book in [shared, inline] {
                let result = read_xlsx(book.as_slice());
                if extra == 0 {
                    assert_eq!(result.unwrap()[0].fields[1], text);
                } else {
                    assert_eq!(result.err(), Some(FIELD_ERROR));
                }
            }
        }
    }
    #[test]
    fn sparse_sheet_enforces_exact_row_and_column_limits() {
        // BL is column 64; a sparse sheet must not bypass limits by having few cells.
        for (line, column) in [(50000, "BL"), (50001, "BL"), (50000, "BM")] {
            let book = sheet_package(&format!(
                r#"<row r="1"><c r="B1"><v>1</v></c></row><row r="{line}"><c r="{column}{line}"><v>42</v></c></row>"#
            ));
            let result = read_xlsx(book.as_slice());
            if line == 50000 && column == "BL" {
                let rows = result.unwrap();
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[1].line, 50000);
                assert_eq!(rows[1].fields.len(), 64);
                assert_eq!(rows[1].fields[63], "42");
            } else {
                assert_eq!(result.err(), Some("工作表超过 50000 行或 64 列"));
            }
        }
    }
    #[test]
    fn sparse_sheet() {
        let rows =
            read_xlsx(workbook(r#"<c r="C3" t="inlineStr"><is><t>12.30</t></is></c>"#).as_slice())
                .unwrap();
        assert_eq!(rows[0].line, 3);
        assert_eq!(rows[0].fields, ["001", "", "12.30"]);
    }
    #[test]
    fn no_cached_formula_or_out_of_bounds() {
        for cell in [
            r#"<c r="B3"><f>1+1</f><v>2</v></c>"#,
            r#"<c r="BM3"><v>2</v></c>"#,
            r#"<c r="B3"><v>1.23</v></c>"#,
        ] {
            assert!(read_xlsx(workbook(cell).as_slice()).is_err());
        }
    }

    use super::*;
    use std::io::Write;
    fn package(last: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for name in [
            "[Content_Types].xml",
            "_rels/.rels",
            "xl/workbook.xml",
            "xl/_rels/workbook.xml.rels",
            last,
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"1234").unwrap();
        }
        zip.finish().unwrap().into_inner()
    }
    #[test]
    fn production_package_limits() {
        fn fixture(parts: usize, expanded: u64) -> Vec<u8> {
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for name in [
                "[Content_Types].xml",
                "_rels/.rels",
                "xl/workbook.xml",
                "xl/_rels/workbook.xml.rels",
                "xl/worksheets/sheet1.xml",
            ] {
                zip.start_file(name, options).unwrap();
                zip.write_all(b"x").unwrap();
            }
            for i in 5..parts {
                zip.start_file(format!("parts/{i}.xml"), options).unwrap();
                if i == 5 {
                    io::copy(&mut io::repeat(b'a').take(expanded - 5), &mut zip).unwrap();
                }
            }
            zip.finish().unwrap().into_inner()
        }
        let cap = 32 * 1024 * 1024;
        let exact = fixture(512, cap);
        assert_eq!(check_xlsx(exact.as_slice()).unwrap(), exact);
        assert_eq!(
            check_xlsx(fixture(513, 6).as_slice()).unwrap_err(),
            "工作簿内部文件超过 512 个"
        );
        assert_eq!(
            check_xlsx(fixture(6, cap + 1).as_slice()).unwrap_err(),
            "工作簿展开后超过 32 MiB"
        );
    }
    #[test]
    fn cumulative_limits() {
        let data = package("xl/worksheets/sheet1.xml");
        assert!(inspect(&data, 20, 5).is_ok());
        assert!(inspect(&data, 19, 5).is_err());
        assert!(inspect(&data, 20, 4).is_err());
    }
    #[test]
    fn reject_invalid_packages() {
        for name in [
            "other.xml",
            "xl/vbaProject.bin",
            "xl/externalLinks/link.xml",
            "../bad.xml",
        ] {
            assert!(check_xlsx(package(name).as_slice()).is_err());
        }
        assert!(check_xlsx(&b"PK\x03\x04bad"[..]).is_err());
        assert!(check_xlsx(&b"a,b"[..]).is_err());
    }
}
