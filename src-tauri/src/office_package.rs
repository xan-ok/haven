use std::io::{self, Cursor, Read};
use std::path::Component;

use quick_xml::{Reader, XmlVersion, events::Event};
use zeroize::Zeroizing;
use zip::ZipArchive;

use crate::vault::VaultError;

fn unsupported() -> VaultError {
    VaultError::new(
        "PREVIEW_INVALID",
        "此文档可能已损坏、受密码保护，或包含外部资源及无法安全预览的内容。可以导出后查阅。",
    )
}

fn validate_xml(bytes: &[u8], relationships: bool) -> Result<(), VaultError> {
    let xml = std::str::from_utf8(bytes).map_err(|_| unsupported())?;
    if xml.contains('\0') {
        return Err(unsupported());
    }
    let mut reader = Reader::from_str(xml);
    let mut root = false;
    let mut field_instruction = false;
    loop {
        match reader.read_event().map_err(|_| unsupported())? {
            Event::Eof => return if root { Ok(()) } else { Err(unsupported()) },
            Event::DocType(_) => return Err(unsupported()),
            Event::Start(tag) | Event::Empty(tag) => {
                field_instruction = tag.local_name().as_ref() == "instrText";
                if relationships {
                    if !root && tag.local_name().as_ref() != "Relationships" {
                        return Err(unsupported());
                    }
                    for attribute in tag.attributes() {
                        let attribute = attribute.map_err(|_| unsupported())?;
                        let key = attribute.key.local_name();
                        let value = attribute
                            .normalized_value(XmlVersion::Implicit1_0)
                            .map_err(|_| unsupported())?;
                        let value = value.trim();
                        if (key.as_ref() == "TargetMode" && value.eq_ignore_ascii_case("external"))
                            || (key.as_ref() == "Target"
                                && (value.starts_with("//")
                                    || value.contains('\\')
                                    || value
                                        .split('/')
                                        .next()
                                        .is_some_and(|part| part.contains(':'))))
                        {
                            return Err(unsupported());
                        }
                    }
                }
                root = true;
            }
            Event::End(_) => field_instruction = false,
            Event::Text(text) if field_instruction => {
                // Reject Office field instructions that can reference files or services.
                let content = text.xml10_content();
                if [
                    "INCLUDEPICTURE",
                    "INCLUDETEXT",
                    "DATABASE",
                    "LINK",
                    "DDE",
                    "DDEAUTO",
                ]
                .iter()
                .any(|instruction| {
                    content
                        .split_whitespace()
                        .next()
                        .is_some_and(|word| word.eq_ignore_ascii_case(instruction))
                }) {
                    return Err(unsupported());
                }
            }
            _ => {}
        }
    }
}

/// Validate a bounded OOXML package before handing the original bytes to
/// Apple's read-only renderer. Nothing is extracted to the filesystem.
pub fn validate_package(bytes: &[u8], suffix: &str) -> Result<(), VaultError> {
    const MAX_EXPANDED_BYTES: u64 = 96 * 1024 * 1024;
    const MAX_XML_BYTES: u64 = 8 * 1024 * 1024;
    let expected = match suffix {
        "docx" => "word/document.xml",
        "xlsx" => "xl/workbook.xml",
        "pptx" => "ppt/presentation.xml",
        _ => return Err(unsupported()),
    };
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| unsupported())?;
    if archive.len() > 2048
        || archive.index_for_name("[Content_Types].xml").is_none()
        || archive.index_for_name(expected).is_none()
    {
        return Err(unsupported());
    }
    archive
        .validate_header_consistency()
        .map_err(|_| unsupported())?;

    let mut remaining = MAX_EXPANDED_BYTES;
    let mut visited = std::collections::HashSet::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|_| unsupported())?;
        let name = entry
            .name()
            .map_err(|_| unsupported())?
            .to_ascii_lowercase();
        if entry.enclosed_name().is_none_or(|path| {
            path.components()
                .any(|component| !matches!(component, Component::Normal(_)))
        }) || !visited.insert(name.clone())
            || entry.is_symlink()
            || name.contains('\\')
            || name.contains("/externallinks/")
            || name.contains("/embeddings/")
            || name == "xl/connections.xml"
            || name.starts_with("xl/querytables/")
            || name.ends_with("vbaproject.bin")
            || [".html", ".htm", ".mhtml", ".svg", ".js", ".css"]
                .iter()
                .any(|extension| name.ends_with(extension))
        {
            return Err(unsupported());
        }
        let size = entry.size();
        remaining = remaining.checked_sub(size).ok_or_else(unsupported)?;
        let mut limited = (&mut entry).take(size + 1);
        if name.ends_with(".xml") || name.ends_with(".rels") {
            if size > MAX_XML_BYTES {
                return Err(unsupported());
            }
            let mut xml = Zeroizing::new(Vec::with_capacity(size as usize));
            if limited.read_to_end(&mut xml).map_err(|_| unsupported())? as u64 != size {
                return Err(unsupported());
            }
            validate_xml(&xml, name.ends_with(".rels"))?;
        } else if io::copy(&mut limited, &mut io::sink()).map_err(|_| unsupported())? != size {
            return Err(unsupported());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    fn package(main: &str, extras: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in [
            ("[Content_Types].xml", b"<Types/>".as_slice()),
            (main, b"<part/>".as_slice()),
        ]
        .into_iter()
        .chain(extras.iter().copied())
        {
            writer
                .start_file(name, options)
                .expect("synthetic package entry");
            writer.write_all(bytes).expect("synthetic package payload");
        }
        writer.finish().expect("synthetic package").into_inner()
    }

    #[test]
    fn accepts_self_contained_office_parts() {
        for (suffix, main) in [
            ("docx", "word/document.xml"),
            ("xlsx", "xl/workbook.xml"),
            ("pptx", "ppt/presentation.xml"),
        ] {
            let bytes = package(
                main,
                &[(
                    "_rels/.rels",
                    br#"<Relationships><Relationship Target="/viewer.xml"/></Relationships>"#,
                )],
            );
            assert!(validate_package(&bytes, suffix).is_ok());
        }
    }

    #[test]
    fn blocks_network_relationships_and_alternate_encodings() {
        let utf16 = "<Relationships/>"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        for payload in [
            br#"<Relationships><Relationship TargetMode="Ext&#101;rnal"/></Relationships>"#
                .as_slice(),
            br#"<Relationships><Relationship Target="//example.invalid/path"/></Relationships>"#
                .as_slice(),
            utf16.as_slice(),
        ] {
            let bytes = package("word/document.xml", &[("_rels/.rels", payload)]);
            assert!(validate_package(&bytes, "docx").is_err());
        }
    }

    #[test]
    fn rejects_active_attachments_and_wrong_document_kind() {
        let bytes = package("word/document.xml", &[]);
        assert!(validate_package(&bytes, "pptx").is_err());
        let bytes = package(
            "word/document.xml",
            &[("word/altChunk.htm", b"<p>content</p>")],
        );
        assert!(validate_package(&bytes, "docx").is_err());
    }
}
