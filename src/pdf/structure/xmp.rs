//! Read the standard document XMP packet without rewriting unrelated RDF.
use super::{Pdf, Result, info::Changes, run};
use crate::pdf::qpdf_command;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

const DC: &str = "http://purl.org/dc/elements/1.1/";
const PDF: &str = "http://ns.adobe.com/pdf/1.3/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

fn packet(doc: &Pdf, catalog: &Value) -> Result<Option<String>> {
    if catalog["/Metadata"].is_null() {
        return Ok(None);
    }
    let id = catalog["/Metadata"]
        .as_str()
        .and_then(|s| s.strip_suffix(" R"))
        .and_then(|s| s.split_once(' '))
        .and_then(|(n, g)| Some((n.parse::<u32>().ok()?, g.parse::<u16>().ok()?)))
        .ok_or("XMP 元数据引用无效。")?;
    let bytes = run(qpdf_command()?
        .current_dir(doc.dir.path())
        .arg("source.pdf")
        .arg(format!("--show-object={},{}", id.0, id.1))
        .arg("--filtered-stream-data"))?;
    let s =
        String::from_utf8(bytes).map_err(|_| "XMP 不是 UTF-8，请确认是否要清空全部文档信息。")?;
    Ok(Some(s))
}

fn field(namespace: Option<&str>, key: &str) -> Option<usize> {
    match (namespace?, key) {
        (DC, "title") | (PDF, "Title") => Some(0),
        (DC, "creator") | (PDF, "Author") => Some(1),
        (DC, "description") | (PDF, "Subject") => Some(2),
        (PDF, "Keywords") | (DC, "subject") => Some(3),
        _ => None,
    }
}

pub(super) fn fields(doc: &Pdf) -> Result<[String; 4]> {
    let (_, catalog) = doc.catalog()?;
    let mut values: [String; 4] = Default::default();
    let Some(s) = packet(doc, &catalog)? else {
        return Ok(values);
    };
    let xml = roxmltree::Document::parse(&s).map_err(|_| "无法读取 XMP。")?;
    for n in xml.descendants().filter(|n| n.is_element()) {
        let tag = n.tag_name();
        if let Some(idx) = field(tag.namespace(), tag.name()) {
            let list = n
                .descendants()
                .filter(|v| v.has_tag_name((RDF, "li")))
                .filter_map(|v| v.text())
                .collect::<Vec<_>>();
            let value = if list.is_empty() {
                n.text().unwrap_or("").to_owned()
            } else if idx == 1 || idx == 3 {
                list.join(", ")
            } else {
                list[0].to_owned()
            };
            if values[idx].is_empty() {
                values[idx] = value;
            }
        }
        for attr in n.attributes() {
            if let Some(idx) = field(attr.namespace(), attr.name())
                && values[idx].is_empty()
            {
                values[idx] = attr.value().into();
            }
        }
    }
    Ok(values)
}

fn edited(s: &str, changes: &Changes) -> Result<Option<String>> {
    let xml = roxmltree::Document::parse(s).map_err(|_| "XMP 格式损坏，无法保留未选字段。")?;
    let mut remove = Vec::new();
    for n in xml.descendants().filter(|n| n.is_element()) {
        let tag = n.tag_name();
        if field(tag.namespace(), tag.name()).is_some_and(|i| changes.fields[i].is_some()) {
            remove.push(n.range());
            continue;
        }
        for attr in n.attributes() {
            if field(attr.namespace(), attr.name()).is_some_and(|i| changes.fields[i].is_some()) {
                remove.push(attr.range());
            }
        }
    }
    if remove.is_empty() {
        return Ok(None);
    }
    // Ranges arrive in document order. An embedded property can be contained
    // inside a whole property already selected for removal.
    let mut result = String::new();
    let mut offset = 0;
    for range in remove {
        if range.start < offset {
            continue;
        }
        result.push_str(&s[offset..range.start]);
        offset = range.end;
    }
    result.push_str(&s[offset..]);
    roxmltree::Document::parse(&result).map_err(|_| "无法安全保留 XMP。")?;
    Ok(Some(result))
}

/// The edited values live in /Info. Remove only the duplicate fields from XMP
/// so a reader cannot synchronize stale values back into the document.
pub(super) fn synchronize(doc: &mut Pdf, catalog: &mut Value, changes: &Changes) -> Result<()> {
    if changes.clear {
        catalog
            .as_object_mut()
            .ok_or("文档目录无效。")?
            .remove("/Metadata");
    } else if let Some(s) = packet(doc, catalog)?
        && let Some(clean) = edited(&s, changes)?
    {
        let id = doc.new_stream(
            json!({"dict":{"/Type":"/Metadata","/Subtype":"/XML"},"data":STANDARD.encode(clean)}),
        );
        catalog["/Metadata"] = json!(id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edit_document_keeps_unselected_xmp_values_and_custom_namespaces() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("plain.pdf");
        std::fs::write(
            &src,
            include_bytes!("../../tools/page_tools/testdata/labels.pdf"),
        )
        .unwrap();
        let mut doc = Pdf::edit(&src).unwrap();
        let (id, mut catalog) = doc.catalog().unwrap();
        let xml = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" xmlns:rdf="{RDF}" xmlns:dc="{DC}" xmlns:pdf="{PDF}" xmlns:other="urn:example">
            <rdf:RDF><rdf:Description pdf:Keywords="旧关键词" other:Title="custom">
            <dc:title><rdf:Alt><rdf:li>旧标题</rdf:li></rdf:Alt></dc:title>
            <dc:creator><rdf:Seq><rdf:li>甲</rdf:li></rdf:Seq></dc:creator>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#
        );
        let meta = doc.new_stream(
            json!({"dict":{"/Type":"/Metadata","/Subtype":"/XML"},"data":STANDARD.encode(xml)}),
        );
        catalog["/Metadata"] = json!(meta);
        doc.set(&id, catalog);
        let input = dir.path().join("input.pdf");
        doc.write(&input).unwrap();
        let output = dir.path().join("output.pdf");
        let mut changes = Changes {
            clear: false,
            fields: [Some("新标题".into()), None, None, Some(String::new())],
        };
        assert_eq!(
            super::super::info::inspect(&input).unwrap().values,
            ["旧标题", "甲", "", "旧关键词"]
        );
        super::super::info::save(&input, &output, &changes).unwrap();
        let doc = Pdf::read(&output).unwrap();
        let xml = packet(&doc, &doc.catalog().unwrap().1).unwrap().unwrap();
        assert!(!xml.contains("旧标题") && !xml.contains("旧关键词") && xml.contains("custom"));
        assert_eq!(
            super::super::info::inspect(&output).unwrap().values,
            ["新标题", "甲", "", ""]
        );
        let clean = dir.path().join("clean.pdf");
        changes.clear = true;
        super::super::info::save(&output, &clean, &changes).unwrap();
        assert!(Pdf::read(&clean).unwrap().catalog().unwrap().1["/Metadata"].is_null());
    }
}
