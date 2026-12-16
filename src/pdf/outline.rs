use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

use tempfile::NamedTempFile;

use super::{bundled_command, page_ops::page_count, qpdf_command, source_snapshot};

/// Publishes only a complete PDF. A name collision, even during publication, never
/// replaces an existing file or requires running Ghostscript a second time.
fn publish(mut staged: NamedTempFile, source: &Path, directory: &Path) -> Result<PathBuf, String> {
    let mut stem = source.file_stem().ok_or("无法取得源文件名")?.to_owned();
    stem.push("_转曲");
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

pub(crate) fn convert(source: &Path, directory: &Path) -> Result<(PathBuf, Option<String>), String> {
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
    let staged = NamedTempFile::new_in(directory).map_err(|e| format!("无法在保存目录创建临时文件：{e}"))?;
    let writer = staged.as_file().try_clone().map_err(|e| format!("无法写入临时文件：{e}"))?;
    // Keep user paths (including '%' page templates) out of Ghostscript's command
    // language. Stream PDF bytes directly to disk, with diagnostics on stderr.
    let result = command.current_dir(snapshot.path())
        .env_remove("GS_OPTIONS").env_remove("GS_LIB").env_remove("GS_DEVICE")
        .args(["-q", "-dSAFER", "-dBATCH", "-dNOPAUSE", "-dPDFSTOPONERROR",
            "-sDEVICE=pdfwrite", "-dNoOutputFonts", "-dAutoRotatePages=/None",
            "-dPreserveAnnots=false", "-sstdout=%stderr", "-sOutputFile=-", "-f", "source.pdf"])
        .stdout(writer).output()
        .map_err(|e| format!("无法启动随程序提供的 Ghostscript，请检查 ghostscript 目录：{e}"))?;
    let diagnostic = String::from_utf8_lossy(&result.stderr);
    let diagnostic = diagnostic.trim();
    if !result.status.success() {
        return Err(format!("Ghostscript 转曲失败（{}）：{diagnostic}", result.status));
    }
    if page_count(staged.path()).map_err(|e| format!("无法验证转曲结果：{e}"))? != pages {
        return Err("转曲后页数与原文件不同，未保存结果".into());
    }
    let output = publish(staged, source, directory)?;
    Ok((output, (!diagnostic.is_empty()).then(|| diagnostic.to_owned())))
}

#[cfg(test)]
#[path = "outline_tests.rs"]
mod tests;
