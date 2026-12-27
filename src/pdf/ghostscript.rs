use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

use tempfile::NamedTempFile;

use super::{bundled_command, page_ops::page_count, qpdf_command, source_snapshot};

#[derive(Clone, Copy)]
pub(crate) enum Operation {
    Outline,
    Flatten,
}

impl Operation {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Outline => "转曲",
            Self::Flatten => "扁平化",
        }
    }
}

/// Publishes only a complete PDF. A name collision, even during publication, never
/// replaces an existing file or requires running Ghostscript a second time.
pub(crate) fn publish(mut staged: NamedTempFile, source: &Path, directory: &Path, name: &str) -> Result<PathBuf, String> {
    let mut stem = source.file_stem().ok_or("无法取得源文件名")?.to_owned();
    stem.push("_");
    stem.push(name);
    let mut number = 1u64;
    loop {
        let mut name = stem.clone();
        if number > 1 {
            name.push(format!(" ({number})"));
        }
        name.push(".pdf");
        let output = directory.join(name);
        match staged.persist_noclobber(&output) {
            Ok(_) => return Ok(output),
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists => {
                staged = e.file;
                number += 1;
            }
            Err(e) => return Err(format!("无法保存 {}：{}", output.display(), e.error)),
        }
    }
}

// Ghostscript rejects explicit /AP null and otherwise paints even stale
// appearances. Normalize only forms, and only on our private input copy.
fn prepare_forms(input: &Path) -> Result<String, String> {
    let metadata = qpdf_command()?.args(["--json", "--json-key=acroform"]).arg(input).output()
        .map_err(|e| format!("无法检查 PDF 表单：{e}"))?;
    if !matches!(metadata.status.code(), Some(0 | 3)) {
        return Err(format!("无法检查 PDF 表单：{}", String::from_utf8_lossy(&metadata.stderr).trim()));
    }
    let data: serde_json::Value = serde_json::from_slice(&metadata.stdout)
        .map_err(|e| format!("无法读取 PDF 表单信息：{e}"))?;
    let form = &data["acroform"];
    if form["hasacroform"] != true {
        return Ok(String::new());
    }
    let mut command = qpdf_command()?;
    let refresh = form["needappearances"] == true;
    if refresh {
        // qpdf substitutes '?' outside its supported encodings. Never publish
        // corrupted field values or silently use their previous appearances.
        let fields = form["fields"].as_array().ok_or("无法读取表单字段")?;
        for field in fields {
            let value = &field["value"];
            if !value.is_null() && value.as_str().is_none_or(|s| !s.is_ascii() || s.starts_with("b:")) {
                return Err("此表单需要重绘，无法可靠保留填写内容。请先用 PDF 阅读器打开并另存，再试一次。".into());
            }
        }
        command.arg("--generate-appearances");
    }
    let result = command.args(["--stream-data=preserve", "--replace-input"]).arg(input).output()
        .map_err(|e| format!("无法准备 PDF 表单：{e}"))?;
    let diagnostic = String::from_utf8_lossy(&result.stderr);
    if !matches!(result.status.code(), Some(0 | 3)) {
        return Err(format!("无法准备 PDF 表单：{}", diagnostic.trim()));
    }
    let mut warning = diagnostic.trim().to_owned();
    if refresh {
        if !warning.is_empty() { warning.push('\n'); }
        warning.push_str("已根据填写内容重绘表单，请核对文字和排版。");
    }
    Ok(warning)
}

pub(crate) fn convert(operation: Operation, source: &Path, directory: &Path) -> Result<(PathBuf, Option<String>), String> {
    let name = operation.name();
    let binary = if cfg!(windows) { "gswin64c.exe" } else { "gs" };
    let mut command = bundled_command("ghostscript", binary)?;
    let snapshot = source_snapshot(source)?;
    let input = snapshot.path().join("source.pdf");
    // Ghostscript also executes PostScript. Only pass a verified PDF snapshot,
    // never a path which can change between inspection and conversion.
    let mut header = [0; 5];
    File::open(&input).and_then(|mut f| f.read_exact(&mut header))
        .map_err(|e| match e.kind() {
            ErrorKind::UnexpectedEof => "PDF 文件不完整，请重新获取原文件。".to_owned(),
            _ => format!("无法读取 PDF 文件头：{e}"),
        })?;
    if &header != b"%PDF-" {
        return Err("文件不是有效的 PDF".into());
    }
    // A permissions-only password can leave a PDF readable. Don't silently
    // strip that protection when rewriting the document.
    let encryption = qpdf_command()?.arg("--is-encrypted").arg(&input).output()
        .map_err(|e| format!("无法运行 qpdf 检查加密状态：{e}"))?;
    match encryption.status.code() {
        Some(0) => return Err("PDF 已加密，请先用“PDF 密码”移除密码。".into()),
        Some(2) => {}
        _ => return Err(format!("无法检查加密状态：{}", String::from_utf8_lossy(&encryption.stderr).trim())),
    }
    // --is-encrypted also exits with 2 for unreadable input. A diagnostic alone
    // can be recoverable, so let qpdf try reading the page tree before failing.
    let pages = page_count(&input).map_err(|error| {
        if encryption.stderr.is_empty() {
            error
        } else {
            "无法读取页数，PDF 可能已损坏。请重新获取文件，或用阅读器另存后重试。".to_owned()
        }
    })?;
    let mut warning = match operation {
        Operation::Outline => String::new(),
        Operation::Flatten => prepare_forms(&input)?,
    };
    let staged = NamedTempFile::new_in(directory).map_err(|e| format!("无法在保存目录创建临时文件：{e}"))?;
    let writer = staged.as_file().try_clone().map_err(|e| format!("无法写入临时文件：{e}"))?;
    // pdfwrite normally uses print visibility and retains switchable layers.
    let options: &[&str] = match operation {
        Operation::Outline => &["-dNoOutputFonts"],
        Operation::Flatten => &["-dPrinted=false", "-dWantsOptionalContent=false", "-dPreserveMarkedContent=false"],
    };
    // Keep user paths (including '%' page templates) out of Ghostscript's command
    // language. Stream PDF bytes directly to disk, with diagnostics on stderr.
    let result = command.current_dir(snapshot.path())
        .env_remove("GS_OPTIONS").env_remove("GS_LIB").env_remove("GS_DEVICE")
        .args(["-q", "-dSAFER", "-dBATCH", "-dNOPAUSE", "-dPDFSTOPONERROR",
            "-sDEVICE=pdfwrite", "-dAutoRotatePages=/None", "-dPreserveAnnots=false"])
        .args(options)
        .args(["-sstdout=%stderr", "-sOutputFile=-", "-f", "source.pdf"])
        .stdout(writer).output()
        .map_err(|e| format!("无法启动随程序提供的 Ghostscript，请检查 ghostscript 目录：{e}"))?;
    let diagnostic = String::from_utf8_lossy(&result.stderr);
    let diagnostic = diagnostic.trim();
    if !result.status.success() {
        return Err(format!("Ghostscript {name}失败（{}）：{diagnostic}", result.status));
    }
    if page_count(staged.path()).map_err(|e| format!("无法验证{name}结果：{e}"))? != pages {
        return Err(format!("{name}后页数与原文件不同，未保存结果"));
    }
    let output = publish(staged, source, directory, name)?;
    if !diagnostic.is_empty() {
        if !warning.is_empty() { warning.push('\n'); }
        warning.push_str(diagnostic);
    }
    Ok((output, (!warning.is_empty()).then_some(warning)))
}

#[cfg(test)]
#[path = "ghostscript_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "flatten_tests.rs"]
mod flatten_tests;
