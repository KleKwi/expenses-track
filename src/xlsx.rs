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

pub fn read_xlsx(reader: impl Read) -> Result<Vec<SourceRow>, &'static str> {
    const INVALID: &str = "工作表无法解析，请重新导出 XLSX";
    let mut book = Xlsx::new(Cursor::new(check_xlsx(reader)?)).map_err(|_| INVALID)?;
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
        let value = match cell.value {
            DataRef::Empty => continue,
            DataRef::String(s) | DataRef::DateTimeIso(s) => s,
            DataRef::SharedString(s) if s.len() <= MAX_FIELD => s.to_owned(),
            DataRef::Int(n) => n.to_string(),
            DataRef::Float(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{n:.0}"),
            DataRef::DateTime(d) if d.is_datetime() => {
                let (y, m, d, h, min, s, _) = d.to_ymd_hms_milli();
                format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}")
            }
            _ => return Err("存在无法精确读取的单元格，请将金额和交易号以文本格式导出"),
        };
        if value.len() > MAX_FIELD || value.contains('\0') {
            return Err("单元格无效或超过 8192 字节");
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

#[cfg(test)]
mod tests {
    use super::read_xlsx;
    fn workbook(cell: &str) -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let sheet = format!(
            r#"<worksheet><sheetData><row r="3"><c r="A3" t="inlineStr"><is><t>001</t></is></c>{cell}</row></sheetData></worksheet>"#
        );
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
        ] {
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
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
