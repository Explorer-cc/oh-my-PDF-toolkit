use super::{Pdf, Result};
use serde_json::{Value, json};
use std::path::Path;

const FIELDS: [&str; 4] = ["/Title", "/Author", "/Subject", "/Keywords"];
pub(crate) struct Metadata {
    pub editable: bool,
    pub summary: String,
    pub values: [String; 4],
}
pub(crate) struct Changes {
    pub clear: bool,
    pub fields: [Option<String>; 4],
}

pub(crate) fn inspect(input: &Path) -> Result<Metadata> {
    let bytes = input.metadata().map_err(|e| e.to_string())?.len();
    let doc = match Pdf::read(input) {
        Ok(doc) => doc,
        Err(e) if e.contains("需要密码") => {
            return Ok(Metadata {
                editable: false,
                values: Default::default(),
                summary: format!(
                    "{} · {} 字节 · 已加密，需先移除打开密码。",
                    input.display(),
                    bytes
                ),
            });
        }
        Err(e) => return Err(e),
    };
    let info = doc.resolve(&doc.trailer()["/Info"]);
    let field = |key: &str| {
        let v = doc.resolve(&info[key]).as_str().unwrap_or("");
        v.strip_prefix("u:").unwrap_or(v).to_owned()
    };
    let other = |key: &str| {
        let v = field(key);
        if v.is_empty() { "—".to_owned() } else { v }
    };
    let writable = doc.data["encrypt"]["encrypted"] == false;
    let summary = format!(
        "{} · PDF {} · {} 页 · {} 字节 · {}\n创建时间 {}    修改时间 {}\n创建工具 {}    生成软件 {}",
        input.file_name().unwrap_or_default().to_string_lossy(),
        doc.data["qpdf"][0]["pdfversion"].as_str().unwrap_or("—"),
        doc.len(),
        bytes,
        if writable {
            "未加密"
        } else {
            "已加密，需先移除密码"
        },
        other("/CreationDate"),
        other("/ModDate"),
        other("/Creator"),
        other("/Producer")
    );
    let mut values = FIELDS.map(field);
    if let Ok(packet) = super::xmp::fields(&doc) {
        for (dst, value) in values.iter_mut().zip(packet) {
            if dst.is_empty() {
                *dst = value;
            }
        }
    }
    Ok(Metadata {
        editable: writable,
        summary,
        values,
    })
}

pub(crate) fn save(input: &Path, output: &Path, changes: &Changes) -> Result<String> {
    let mut doc = Pdf::edit(input)?;
    let mut trailer = doc.trailer().clone();
    if !trailer.is_object() {
        return Err("文档尾部信息无效。".into());
    }
    if changes.clear {
        trailer.as_object_mut().unwrap().remove("/Info");
    } else {
        let mut info = doc.resolve(&trailer["/Info"]).clone();
        if info.is_null() {
            info = json!({})
        }
        let map = info.as_object_mut().ok_or("文档信息格式错误。")?;
        for (key, field) in FIELDS.iter().zip(&changes.fields) {
            if let Some(v) = field {
                if v.is_empty() {
                    map.remove(*key);
                } else {
                    map.insert((*key).to_owned(), Value::String(format!("u:{v}")));
                }
            }
        }
        let id = doc.alloc();
        doc.set(&id, info);
        trailer["/Info"] = json!(id);
    }
    let (id, mut catalog) = doc.catalog()?;
    super::xmp::synchronize(&mut doc, &mut catalog, changes)?;
    doc.set(&id, catalog);
    doc.patch["qpdf"][1]["trailer"] = json!({"value":trailer});
    doc.write(output)?;
    Ok(String::new())
}
