//! Bounded container decoding. Template validation must precede posting.
#[path = "duplicates.rs"]
mod duplicates;

/// Hash the exact source bytes, before decoding or stripping a BOM.
#[cfg(windows)]
pub fn statement_digest(bytes: &[u8]) -> Result<[u8; 32], &'static str> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let len = u32::try_from(bytes.len()).map_err(|_| "账单长度超出摘要计算范围")?;
    let mut digest = [0u8; 32];
    // SAFETY: Windows 10+ SHA-256 pseudo-handle, no secret; both buffers
    // remain live for this synchronous call, with exact byte lengths.
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            bytes.as_ptr(),
            len,
            digest.as_mut_ptr(),
            digest.len() as u32,
        )
    };
    if status < 0 {
        return Err("账单摘要计算失败");
    }
    Ok(digest)
}

#[cfg(all(test, windows))]
#[test]
fn statement_digest_matches_sha256_and_preserves_raw_bytes() {
    for (input, expected) in [
        (
            b"".as_slice(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            b"abc".as_slice(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
    ] {
        let actual = statement_digest(input)
            .unwrap()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(actual, expected);
    }
    assert_ne!(
        statement_digest(b"abc").unwrap(),
        statement_digest(b"\xef\xbb\xbfabc").unwrap()
    );
    assert_ne!(
        statement_digest(b"abc\n").unwrap(),
        statement_digest(b"abc\r\n").unwrap()
    );
}
#[path = "template.rs"]
mod template;
pub use duplicates::{Decision, Original, Peer, compare};
pub(crate) use template::valid_day;
#[path = "alipay.rs"]
pub mod alipay;
#[path = "xlsx.rs"]
mod xlsx;
use std::io::Read;
pub use template::{Candidate, Outcome, ledger_v1};
pub use xlsx::decode as decode_workbook;
#[cfg(test)]
pub(crate) use xlsx::tests::wallet_sheet;
pub use xlsx::{check_xlsx, read_xlsx};
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_ROWS: usize = 50000;

/// Format of the verified input, not the original merchant or account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatementFormat {
    Ledger,
    ExportV1,
    ExportV2,
    Alipay,
    Wechat,
}
impl StatementFormat {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Ledger => "ledger-v1",
            Self::ExportV1 => "export-v1",
            Self::ExportV2 => "export-v2",
            Self::Alipay => "alipay",
            Self::Wechat => "wechat",
        }
    }
}
pub fn decode_statement(bytes: &[u8]) -> Result<(StatementFormat, Vec<Candidate>), String> {
    use StatementFormat::*;
    if bytes.starts_with(b"PK\x03\x04") {
        return xlsx::decode_statement(bytes);
    }
    let raw = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let format = if raw.starts_with(b"expenses-track-v1,") {
        ExportV1
    } else if raw.starts_with(b"expenses-track-v2,") {
        ExportV2
    } else if raw.starts_with("账本流水-v1".as_bytes())
        || raw.starts_with("\"账本流水-v1".as_bytes())
    {
        return Ok((Ledger, ledger_v1(&read_csv(bytes)?)?));
    } else {
        return Ok((Alipay, alipay::decode(bytes)?));
    };
    Ok((format, crate::storage::decode_export(bytes)?))
}
#[test]
fn verified_statement_format() {
    let sheet = wallet_sheet(&[("8.90", "群收款", "已到账", "收入", "001")]);
    assert_eq!(decode_statement(&sheet).unwrap().0, StatementFormat::Wechat);
    assert_eq!(
        decode_statement(alipay::tests::sample().as_bytes())
            .unwrap()
            .0,
        StatementFormat::Alipay
    );
    assert!(decode_statement(b"expenses-track-v2,broken").is_err());
}
pub const MAX_COLUMNS: usize = 64;
pub const MAX_FIELD: usize = 8192;
#[derive(Debug)]
pub struct SourceRow {
    pub line: usize,
    pub fields: Vec<String>,
}
pub fn read_limited(reader: impl Read) -> Result<Vec<u8>, &'static str> {
    let mut data = Vec::new();
    reader
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| "无法读取账单")?;
    if data.len() > MAX_BYTES {
        return Err("文件超过 10 MiB");
    }
    if data.is_empty() {
        return Err("文件为空");
    }
    Ok(data)
}
// csv tolerates malformed quotes. Reject them and excessive widths before allocating records.
fn validate(text: &str) -> Result<Vec<usize>, &'static str> {
    #[derive(PartialEq, Clone, Copy)]
    enum State {
        Start,
        Plain,
        Quoted,
        Closed,
    }
    use State::*;
    let mut state = Start;
    let (mut line, mut start, mut cols, mut size) = (1, 1, 1, 0);
    let mut lines = vec![];
    let mut bytes = text.bytes().chain([b'\n']).peekable();
    while let Some(b) = bytes.next() {
        if b == 0 {
            return Err("不是文本 CSV");
        }
        if matches!(b, b'\r' | b'\n') {
            let pair = b == b'\r' && bytes.peek() == Some(&b'\n');
            if pair {
                bytes.next();
            }
            line += 1;
            if state != Quoted {
                if cols > 1 || state != Start {
                    lines.push(start);
                }
                if lines.len() > MAX_ROWS {
                    return Err("账单超过 50000 行");
                }
                start = line;
                cols = 1;
                size = 0;
                state = Start;
                continue;
            }
            size += usize::from(pair);
        }
        match (b, state) {
            (b'"', Start) => {
                state = Quoted;
                continue;
            }
            (b'"', Quoted) => {
                state = Closed;
                continue;
            }
            (b'"', Closed) => state = Quoted,
            (b',', s) if s != Quoted => {
                cols += 1;
                if cols > MAX_COLUMNS {
                    return Err("账单超过 64 列");
                }
                state = Start;
                size = 0;
                continue;
            }
            (_, Closed) | (b'"', Plain) => return Err("CSV 引号格式错误"),
            (_, Start) => state = Plain,
            _ => {}
        }
        size += 1;
        if size > MAX_FIELD {
            return Err("字段超过 8192 字节");
        }
    }
    if state == Quoted {
        return Err("CSV 引号未闭合");
    }
    Ok(lines)
}
pub fn read_csv(reader: impl Read) -> Result<Vec<SourceRow>, &'static str> {
    let data = read_limited(reader)?;
    let text = std::str::from_utf8(&data).map_err(|_| "请另存为 UTF-8 CSV")?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines = validate(text)?;
    let mut csv = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut rows = Vec::with_capacity(lines.len());
    for record in csv.records() {
        let record = record.map_err(|_| "CSV 记录无法读取")?;
        let line = *lines.get(rows.len()).ok_or("CSV 行号不一致")?;
        rows.push(SourceRow {
            line,
            fields: record.iter().map(str::to_owned).collect(),
        });
    }
    if rows.len() != lines.len() || !rows.iter().any(|r| r.fields.len() > 1) {
        return Err("未找到 CSV 表格");
    }
    Ok(rows)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn physical_lines() {
        let rows = read_csv(
            "\u{feff}说明\r\n\r\n金额,备注\r\n12.30,\"早,餐\r\n\"\"店\"\"\"\r\n001,=1+2".as_bytes(),
        )
        .unwrap();
        assert_eq!(
            rows.iter().map(|r| r.line).collect::<Vec<_>>(),
            [1, 3, 4, 6]
        );
        assert_eq!(rows[0].fields, ["说明"]);
        assert_eq!(rows[2].fields, ["12.30", "早,餐\r\n\"店\""]);
        assert_eq!(rows[3].fields, ["001", "=1+2"]);
    }
    #[test]
    fn malformed() {
        for s in [
            "",
            "a,b\n1,\"bad",
            "x,\"y\"z",
            "a,b\"",
            "a,\0",
            "not a table",
        ] {
            assert!(read_csv(s.as_bytes()).is_err());
        }
        assert!(read_csv(&[0xff, b','][..]).is_err());
    }
    #[test]
    fn limits() {
        for n in [0, 1] {
            assert_eq!(
                read_limited(std::io::repeat(1).take((MAX_BYTES + n) as u64)).is_ok(),
                n == 0
            );
            assert_eq!(validate(&"x\n".repeat(MAX_ROWS + n)).is_ok(), n == 0);
            assert_eq!(validate(&",".repeat(MAX_COLUMNS - 1 + n)).is_ok(), n == 0);
            assert_eq!(validate(&"x".repeat(MAX_FIELD + n)).is_ok(), n == 0);
        }
    }
}
