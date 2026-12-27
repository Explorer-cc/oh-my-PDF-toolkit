//! Structural editing. Original streams remain in qpdf, except for the page
//! painting instructions needed to turn source pages into reusable forms.
use super::{qpdf_command, source_snapshot};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::{NamedTempFile, TempDir};

pub(crate) mod compression;
pub(crate) mod info;
pub(crate) mod outlines;
pub(crate) mod sheets;
mod xmp;
pub(crate) use outlines::restore_bookmarks;
type Result<T> = std::result::Result<T, String>;

fn run(command: &mut Command) -> Result<Vec<u8>> {
    let r = command
        .output()
        .map_err(|e| format!("无法启动 qpdf：{e}"))?;
    if !r.status.success() {
        let detail = String::from_utf8_lossy(&r.stderr);
        return Err(if detail.contains("invalid password") {
            "此文件需要密码，请先使用“PDF 密码”另存无密码副本。".into()
        } else {
            format!("无法安全处理文档：{}", detail.trim())
        });
    }
    Ok(r.stdout)
}

pub(super) struct Pdf {
    pub(super) dir: TempDir,
    pub(super) data: Value,
    patch: Value,
    next: u64,
}

impl Pdf {
    fn read(input: &Path) -> Result<Self> {
        let dir = source_snapshot(input)?;
        let bytes = run(qpdf_command()?.current_dir(dir.path()).args([
            "source.pdf",
            "--json=2",
            "--json-key=pages",
            "--json-key=qpdf",
            "--json-key=outlines",
            "--json-key=encrypt",
            "--json-stream-data=none",
            "--suppress-password-recovery",
            "--decode-level=none",
        ]))?;
        let data: Value =
            serde_json::from_slice(&bytes).map_err(|e| format!("读取 PDF 结构失败：{e}"))?;
        let header = &data["qpdf"][0];
        let next = header["maxobjectid"]
            .as_u64()
            .filter(|n| *n < i32::MAX as u64)
            .ok_or("PDF 对象编号无效")?;
        let patch = json!({"qpdf":[header,{}]});
        let doc = Self {
            dir,
            data,
            patch,
            next,
        };
        if doc.len() == 0 {
            return Err("文档没有页面。".into());
        }
        Ok(doc)
    }

    pub(super) fn edit(input: &Path) -> Result<Self> {
        let doc = Self::read(input)?;
        if doc.data["encrypt"]["encrypted"] != false {
            return Err("请先使用“PDF 密码”移除加密。".into());
        }
        Ok(doc)
    }

    pub(super) fn len(&self) -> usize {
        self.data["pages"].as_array().map_or(0, Vec::len)
    }
    pub(super) fn dict(&self, id: &str) -> &Value {
        &self.data["qpdf"][1][format!("obj:{id}")]["value"]
    }
    pub(super) fn resolve<'a>(&'a self, v: &'a Value) -> &'a Value {
        match v.as_str() {
            Some(s) if s.ends_with(" R") && s.starts_with(|c: char| c.is_ascii_digit()) => {
                self.dict(s)
            }
            _ => v,
        }
    }
    pub(super) fn trailer(&self) -> &Value {
        &self.data["qpdf"][1]["trailer"]["value"]
    }
    pub(super) fn catalog(&self) -> Result<(String, Value)> {
        let id = self.trailer()["/Root"].as_str().ok_or("缺少文档目录。")?;
        if !self.dict(id).is_object() {
            return Err("文档目录格式无效。".into());
        }
        Ok((id.to_owned(), self.dict(id).clone()))
    }
    pub(super) fn alloc(&mut self) -> String {
        self.next += 1;
        format!("{} 0 R", self.next)
    }
    pub(super) fn set(&mut self, id: &str, dict: Value) {
        self.patch["qpdf"][1][format!("obj:{id}")] = json!({"value":dict});
    }
    pub(super) fn new_stream(&mut self, stream: Value) -> String {
        let id = self.alloc();
        self.patch["qpdf"][1][format!("obj:{id}")] = json!({"stream":stream});
        id
    }
    pub(super) fn modified(&self) -> Result<PathBuf> {
        let path = self.dir.path().join("result.pdf");
        let mut writer = BufWriter::new(
            File::create(self.dir.path().join("edits.json")).map_err(|e| e.to_string())?,
        );
        serde_json::to_writer(&mut writer, &self.patch).map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
        drop(writer);
        run(qpdf_command()?.current_dir(self.dir.path()).args([
            "source.pdf",
            "--update-from-json=edits.json",
            "result.pdf",
        ]))?;
        Ok(path)
    }
    pub(super) fn write(self, output: &Path) -> Result<()> {
        let result = self.modified()?;
        publish(&result, output)
    }
}

pub(super) fn publish(result: &Path, output: &Path) -> Result<()> {
    let mut temp = NamedTempFile::new_in(output.parent().unwrap_or(Path::new(".")))
        .map_err(|e| format!("无法暂存文件：{e}"))?;
    std::io::copy(
        &mut File::open(result).map_err(|e| e.to_string())?,
        temp.as_file_mut(),
    )
    .map_err(|e| e.to_string())?;
    temp.persist_noclobber(output)
        .map_err(|e| format!("无法保存 {}：{}", output.display(), e.error))?;
    Ok(())
}

/// A sibling can be created between choosing this name and saving. Every caller
/// still publishes with persist_noclobber.
pub(crate) fn next_name(folder: &Path, stem: &str) -> Result<PathBuf> {
    for i in 1..=100_000 {
        let name = if i == 1 {
            format!("{stem}.pdf")
        } else {
            format!("{stem} ({i}).pdf")
        };
        let p = folder.join(name);
        if !p.try_exists().map_err(|e| format!("无法检查文件名：{e}"))? {
            return Ok(p);
        }
    }
    Err("目录中同名文件过多。".into())
}

pub(crate) fn batch(
    inputs: &[PathBuf],
    folder: &Path,
    suffix: &str,
    mut task: impl FnMut(&Path, &Path) -> Result<String>,
) -> String {
    let mut lines = Vec::new();
    let mut ok = 0;
    for input in inputs {
        let name = input.file_stem().unwrap_or_default().to_string_lossy();
        let step = next_name(folder, &format!("{name}_{suffix}")).and_then(|output| {
            task(input, &output).map(|note| format!("{}  {note}", output.display()))
        });
        match step {
            Ok(line) => {
                lines.push(line);
                ok += 1;
            }
            Err(e) => lines.push(format!("{}  失败：{e}", input.display())),
        }
    }
    format!(
        "成功 {ok} 份，失败 {} 份\n{}",
        inputs.len() - ok,
        lines.join("\n")
    )
}

pub(crate) fn preview(input: &Path, page: usize) -> Result<image::RgbImage> {
    let pdf = super::render::Document::open(input)?;
    let i = page.checked_sub(1).ok_or("请输入有效页码。")?;
    let (w, h) = pdf.size(i)?;
    let scale = (1040.0 / w).min(1300.0 / h);
    pdf.render(
        i,
        (w * scale).round().max(1.) as u32,
        (h * scale).round().max(1.) as u32,
    )
}

#[cfg(test)]
mod tests;
