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
#[cfg(test)]
mod tests {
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
