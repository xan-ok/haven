use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};

use quick_xml::{
    Reader, XmlVersion,
    events::{BytesStart, Event},
};
use serde::Serialize;
use zeroize::Zeroizing;
use zip::ZipArchive;

use crate::vault::VaultError;

const MAX_SHEETS: usize = 16;
const MAX_ROWS: usize = 300;
const MAX_COLUMNS: usize = 32;
const MAX_CELL_CHARS: usize = 2048;
const MAX_OUTPUT_BYTES: usize = 384 * 1024;
const MAX_XML_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Serialize)]
pub struct WorkbookPreview {
    sheets: Vec<Sheet>,
    truncated: bool,
}

#[derive(Serialize)]
struct Sheet {
    name: String,
    rows: Vec<Row>,
}

#[derive(Serialize)]
struct Row {
    number: usize,
    cells: Vec<String>,
}

fn invalid() -> VaultError {
    VaultError::new(
        "PREVIEW_INVALID",
        "无法读取工作表。文件可能已损坏或采用了暂不支持的结构。可以导出后查看。",
    )
}

fn read_part(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
) -> Result<Zeroizing<String>, VaultError> {
    let file = archive.by_name(name).map_err(|_| invalid())?;
    let len = file.size();
    if len > MAX_XML_BYTES {
        return Err(invalid());
    }
    let mut xml = Zeroizing::new(String::new());
    if file
        .take(len + 1)
        .read_to_string(&mut xml)
        .map_err(|_| invalid())? as u64
        != len
    {
        return Err(invalid());
    }
    Ok(xml)
}

fn attr(tag: &BytesStart<'_>, key: &str) -> Result<Option<String>, VaultError> {
    for attribute in tag.attributes() {
        let attribute = attribute.map_err(|_| invalid())?;
        if attribute.key.local_name().as_ref() == key {
            return attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map(|value| Some(value.into_owned()))
                .map_err(|_| invalid());
        }
    }
    Ok(None)
}

fn tags<'a>(
    xml: &'a str,
    name: &str,
    mut read: impl FnMut(&BytesStart<'a>) -> Result<(), VaultError>,
) -> Result<(), VaultError> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(tag) | Event::Empty(tag) if tag.local_name().as_ref() == name => {
                read(&tag)?
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

fn relationships(xml: &str) -> Result<HashMap<String, String>, VaultError> {
    let mut paths = HashMap::new();
    tags(xml, "Relationship", |tag| {
        let role = attr(tag, "Type")?.ok_or_else(invalid)?;
        if !role.ends_with("/worksheet") {
            return Ok(());
        }
        let target = attr(tag, "Target")?.ok_or_else(invalid)?;
        let target = if let Some(absolute) = target.strip_prefix('/') {
            absolute.to_owned()
        } else {
            format!("xl/{target}")
        };
        if !target.starts_with("xl/worksheets/")
            || target
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
            || !target.ends_with(".xml")
        {
            return Err(invalid());
        }
        if paths
            .insert(attr(tag, "Id")?.ok_or_else(invalid)?, target)
            .is_some()
        {
            return Err(invalid());
        }
        Ok(())
    })?;
    Ok(paths)
}

fn text(reader: &mut Reader<&[u8]>, tag: &BytesStart<'_>) -> Result<String, VaultError> {
    let raw = reader.read_text(tag.name()).map_err(|_| invalid())?;
    quick_xml::escape::unescape(&raw)
        .map(|value| value.into_owned())
        .map_err(|_| invalid())
}

fn collect_text(reader: &mut Reader<&[u8]>, container: &str) -> Result<String, VaultError> {
    let mut value = String::new();
    loop {
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(tag) if tag.local_name().as_ref() == "t" => {
                value.push_str(&text(reader, &tag)?)
            }
            Event::Start(tag) if tag.local_name().as_ref() == "rPh" => {
                reader.read_to_end(tag.name()).map_err(|_| invalid())?;
            }
            Event::End(tag) if tag.local_name().as_ref() == container => return Ok(value),
            Event::Eof => return Err(invalid()),
            _ => {}
        }
    }
}

fn shared_strings(xml: &str) -> Result<Vec<String>, VaultError> {
    let mut reader = Reader::from_str(xml);
    let mut values = Vec::new();
    loop {
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(tag) if tag.local_name().as_ref() == "si" => {
                values.push(collect_text(&mut reader, "si")?)
            }
            Event::Empty(tag) if tag.local_name().as_ref() == "si" => values.push(String::new()),
            Event::Eof => return Ok(values),
            _ => {}
        }
        if values.len() > 100_000 {
            return Err(invalid());
        }
    }
}

fn column_index(reference: &str) -> Option<usize> {
    let letters = reference.bytes().take_while(u8::is_ascii_uppercase);
    let mut column = 0usize;
    for letter in letters {
        column = column
            .checked_mul(26)?
            .checked_add(usize::from(letter - b'A' + 1))?;
    }
    column.checked_sub(1)
}

fn cell_value<'a>(
    reader: &mut Reader<&[u8]>,
    kind: &str,
    shared: &'a [String],
) -> Result<Cow<'a, str>, VaultError> {
    let mut cached = String::new();
    let mut formula = false;
    loop {
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(tag) if tag.local_name().as_ref() == "v" => cached = text(reader, &tag)?,
            Event::Start(tag) if tag.local_name().as_ref() == "is" => {
                cached = collect_text(reader, "is")?
            }
            Event::Start(tag) | Event::Empty(tag) if tag.local_name().as_ref() == "f" => {
                formula = true
            }
            Event::End(tag) if tag.local_name().as_ref() == "c" => break,
            Event::Eof => return Err(invalid()),
            _ => {}
        }
    }
    if formula && cached.is_empty() {
        return Ok(Cow::Borrowed("未保存公式结果"));
    }
    match kind {
        "s" if !cached.is_empty() => {
            let index = cached.trim().parse::<usize>().map_err(|_| invalid())?;
            shared
                .get(index)
                .map(|value| Cow::Borrowed(value.as_str()))
                .ok_or_else(invalid)
        }
        "b" if cached.trim() == "0" => Ok(Cow::Borrowed("FALSE")),
        "b" if cached.trim() == "1" => Ok(Cow::Borrowed("TRUE")),
        _ => Ok(Cow::Owned(cached)),
    }
}

fn row_cells(
    reader: &mut Reader<&[u8]>,
    shared: &[String],
    remaining: &mut usize,
    truncated: &mut bool,
) -> Result<Vec<String>, VaultError> {
    let mut cells = Vec::new();
    let mut next_column = 0;
    loop {
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(tag) if tag.local_name().as_ref() == "c" => {
                let column = attr(&tag, "r")?
                    .and_then(|reference| column_index(&reference))
                    .unwrap_or(next_column);
                next_column = column.saturating_add(1);
                if column >= MAX_COLUMNS || *remaining == 0 {
                    *truncated = true;
                    reader.read_to_end(tag.name()).map_err(|_| invalid())?;
                    continue;
                }
                let kind = attr(&tag, "t")?.unwrap_or_default();
                let value = cell_value(reader, &kind, shared)?;
                let mut end = value.len().min(MAX_CELL_CHARS).min(*remaining);
                while !value.is_char_boundary(end) {
                    end -= 1;
                }
                *truncated |= end < value.len();
                *remaining -= end;
                if cells.len() <= column {
                    cells.resize(column + 1, String::new());
                }
                cells[column] = value[..end].to_owned();
            }
            Event::Empty(tag) if tag.local_name().as_ref() == "c" => {
                next_column = attr(&tag, "r")?
                    .and_then(|reference| column_index(&reference))
                    .unwrap_or(next_column)
                    .saturating_add(1);
            }
            Event::End(tag) if tag.local_name().as_ref() == "row" => return Ok(cells),
            Event::Eof => return Err(invalid()),
            _ => {}
        }
    }
}

fn read_rows(
    xml: &str,
    shared: &[String],
    remaining: &mut usize,
    truncated: &mut bool,
) -> Result<Vec<Row>, VaultError> {
    let mut reader = Reader::from_str(xml);
    let mut rows = BTreeMap::new();
    let mut next_row = 1;
    loop {
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(tag) if tag.local_name().as_ref() == "row" => {
                let number = attr(&tag, "r")?
                    .map(|row| row.parse::<usize>())
                    .transpose()
                    .map_err(|_| invalid())?
                    .unwrap_or(next_row);
                next_row = number.saturating_add(1);
                if rows.len() >= MAX_ROWS || *remaining == 0 {
                    *truncated = true;
                    break;
                }
                if number == 0 || number > 1_048_576 || rows.contains_key(&number) {
                    return Err(invalid());
                }
                let cells = row_cells(&mut reader, shared, remaining, truncated)?;
                rows.insert(number, cells);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(rows
        .into_iter()
        .map(|(number, cells)| Row { number, cells })
        .collect())
}

pub fn preview(bytes: &[u8]) -> Result<WorkbookPreview, VaultError> {
    crate::office_package::validate_package(bytes, "xlsx")?;
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid())?;
    let workbook = read_part(&mut archive, "xl/workbook.xml")?;
    let relationships = relationships(&read_part(&mut archive, "xl/_rels/workbook.xml.rels")?)?;
    let shared = if archive.index_for_name("xl/sharedStrings.xml").is_some() {
        shared_strings(&read_part(&mut archive, "xl/sharedStrings.xml")?)?
    } else {
        Vec::new()
    };
    let mut sheets = Vec::new();
    let mut truncated = false;
    let mut remaining = MAX_OUTPUT_BYTES;
    tags(&workbook, "sheet", |tag| {
        if attr(tag, "state")?.is_some_and(|state| state != "visible") {
            return Ok(());
        }
        let id = attr(tag, "id")?.ok_or_else(invalid)?;
        let Some(path) = relationships.get(&id) else {
            // For example, an Excel chartsheet has no cell grid.
            truncated = true;
            return Ok(());
        };
        if sheets.len() == MAX_SHEETS || remaining == 0 {
            truncated = true;
            return Ok(());
        }
        let name = attr(tag, "name")?
            .filter(|name| name.len() <= 128 && !name.is_empty())
            .ok_or_else(invalid)?;
        let xml = read_part(&mut archive, path)?;
        let rows = read_rows(&xml, &shared, &mut remaining, &mut truncated)?;
        sheets.push(Sheet { name, rows });
        Ok(())
    })?;
    if sheets.is_empty() {
        return Err(invalid());
    }
    Ok(WorkbookPreview { sheets, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn workbook_fixture(extra_rows: &str) -> Vec<u8> {
        let primary = format!(
            r#"<worksheet><sheetData><row r="2"><c r="A2" t="s"><v>0</v></c><c r="C2"><f>21*2</f><v>42</v></c><c r="D2" t="b"><v>1</v></c><c r="E2"><f>REF()</f></c></row>{extra_rows}</sheetData></worksheet>"#,
        );
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, contents) in [
            ("[Content_Types].xml", "<Types/>"),
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Primary" r:id="rId8"/><sheet name="Second" r:id="rId3"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId3" Type="base/worksheet" Target="/xl/worksheets/other.xml"/><Relationship Id="rId8" Type="base/worksheet" Target="worksheets/details.xml"/></Relationships>"#,
            ),
            (
                "xl/sharedStrings.xml",
                r#"<sst><si><r><t>中文</t></r><r><t>&amp; details</t></r></si></sst>"#,
            ),
            ("xl/worksheets/details.xml", primary.as_str()),
            (
                "xl/worksheets/other.xml",
                r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Second sheet</t></is></c></row></sheetData></worksheet>"#,
            ),
        ] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .expect("fixture entry");
            writer.write_all(contents.as_bytes()).expect("fixture XML");
        }
        writer.finish().expect("fixture zip").into_inner()
    }

    #[test]
    fn reads_sheet_order_and_sparse_cells_with_cached_values() {
        let result = preview(&workbook_fixture("")).expect("workbook reads");
        assert!(!result.truncated);
        assert_eq!(result.sheets[0].name, "Primary");
        assert_eq!(result.sheets[0].rows[0].number, 2);
        assert_eq!(
            result.sheets[0].rows[0].cells,
            ["中文& details", "", "42", "TRUE", "未保存公式结果"]
        );
        assert_eq!(result.sheets[1].name, "Second");
        assert_eq!(result.sheets[1].rows[0].cells, ["Second sheet"]);
    }

    #[test]
    fn caps_columns_and_marks_a_partial_workbook() {
        let result = preview(&workbook_fixture(
            r#"<row r="3"><c r="XFD3" t="inlineStr"><is><t>omitted</t></is></c></row>"#,
        ))
        .expect("bounded preview");
        assert!(result.truncated);
        assert!(result.sheets[0].rows[1].cells.is_empty());
    }
}
