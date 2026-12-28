#[cfg(embedded_engines)]
mod embedded;
pub(crate) mod extract_rule;
#[cfg(test)]
pub(crate) mod fixture;
pub(crate) mod ghostscript;
pub(crate) mod marks;
pub(crate) mod page_edit;
pub(crate) mod page_ops;
pub(crate) mod password;
pub(crate) mod pictures;
pub(crate) mod raster_pdf;
pub(crate) mod render;
pub(crate) mod scans;
pub(crate) mod structure;
pub(crate) mod watermark;
pub(crate) mod width;

use std::borrow::Cow;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use same_file::Handle;
use tempfile::NamedTempFile;

#[derive(Clone, Debug)]
pub struct MergeInput {
    pub path: PathBuf,
    /// 空白表示全部页面；其余按输入顺序选页，例如 2,5,8-12。
    pub pages: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceStamp {
    len: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
}

impl SourceStamp {
    pub(crate) fn read(input: &Path) -> Result<Self, String> {
        let metadata = input
            .metadata()
            .map_err(|e| format!("无法读取源文件信息：{e}"))?;
        Ok(Self {
            len: metadata.len(),
            modified: metadata
                .modified()
                .map_err(|e| format!("无法读取修改时间：{e}"))?,
            created: metadata.created().ok(),
        })
    }

    pub(crate) fn check(&self, input: &Path) -> Result<(), String> {
        match Self::read(input) {
            Ok(current) if current == *self => Ok(()),
            Ok(_) => Err("源文件已更改，请重新预览。".into()),
            Err(e) => Err(format!("{e}，请重新预览。")),
        }
    }
}

#[cfg(embedded_engines)]
use embedded::engine_dir;

#[cfg(not(embedded_engines))]
fn engine_dir(folder: &str) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("找不到程序位置：{e}"))?;
    let dir = exe.parent().ok_or("找不到程序目录")?;
    // Cargo puts its test executables in <profile>/deps, one level below the app.
    #[cfg(test)]
    let dir = if dir.ends_with("deps") {
        dir.parent().ok_or("找不到测试程序目录")?
    } else {
        dir
    };
    Ok(dir.join(folder))
}

fn qpdf_command() -> Result<Command, String> {
    let binary = if cfg!(windows) { "qpdf.exe" } else { "qpdf" };
    bundled_command("engine", binary)
}

fn bundled_command(folder: &str, binary: &str) -> Result<Command, String> {
    let command = Command::new(engine_dir(folder)?.join("bin").join(binary));
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = command;
        command.creation_flags(CREATE_NO_WINDOW);
        command
    };
    Ok(command)
}

fn source_snapshot(source: &Path) -> Result<tempfile::TempDir, String> {
    use std::{fs::File, io};
    // Inspect and transform exactly the same bytes, even if another app replaces the
    // selected path between processes. An ASCII relative name also works on Windows
    // when the source or temporary directory contains unpaired UTF-16 surrogates.
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let directory = builder
        .prefix("pdf-toolkit-")
        .tempdir()
        .map_err(|e| format!("无法创建临时目录：{e}"))?;
    let mut input = File::open(source).map_err(|e| format!("无法打开输入文件：{e}"))?;
    let mut snapshot = File::create_new(directory.path().join("source.pdf"))
        .map_err(|e| format!("无法创建临时文件：{e}"))?;
    io::copy(&mut input, &mut snapshot).map_err(|e| format!("无法读取输入文件：{e}"))?;
    drop(snapshot);
    Ok(directory)
}

fn positive_page(s: &str) -> Option<i32> {
    s.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| s.parse().ok())
        .flatten()
        .filter(|&n| n > 0)
}

fn page_span(part: &str) -> Result<(usize, usize), &'static str> {
    let invalid = "页码须为正整数，范围从小到大填写，例如 2,5,8-12";
    let parse = |s: &str| positive_page(s.trim()).map(|n| n as usize).ok_or(invalid);
    match part.split_once(['-', '–']) {
        Some((a, b)) => {
            let (a, b) = (parse(a)?, parse(b)?);
            if b < a { Err(invalid) } else { Ok((a, b)) }
        }
        None => parse(part).map(|n| (n, n)),
    }
}

fn page_range(text: &str) -> Result<Cow<'_, str>, &'static str> {
    use std::fmt::Write as _;
    let text = text.trim();
    if text.is_empty() {
        return Ok(Cow::Borrowed("1-z"));
    }
    let mut range = String::with_capacity(text.len());
    for part in text.split([',', '，']) {
        let (first, last) = page_span(part)?;
        if !range.is_empty() {
            range.push(',');
        }
        write!(range, "{first}").expect("writing to String");
        if first != last {
            write!(range, "-{last}").expect("writing to String");
        }
    }
    Ok(Cow::Owned(range))
}

/// Expand the same selectors accepted by the structural engine into zero-based indices.
pub(crate) fn pages(text: &str, count: usize) -> Result<Vec<usize>, String> {
    if text.trim().is_empty() {
        return Ok((0..count).collect());
    }
    let mut result = Vec::new();
    for part in text.split([',', '，']) {
        let (first, last) = page_span(part)?;
        if last > count {
            return Err(format!("文件共 {count} 页，没有第 {last} 页"));
        }
        result
            .try_reserve(last - first + 1)
            .map_err(|_| "选页范围过大")?;
        result.extend(first - 1..last);
    }
    Ok(result)
}

pub(crate) fn protect_output<'a>(
    output: &Path,
    sources: impl IntoIterator<Item = &'a Path>,
) -> Result<(), String> {
    let dest = match Handle::from_path(output) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("无法检查输出文件 {}：{e}", output.display())),
    };
    for path in sources {
        let source =
            Handle::from_path(path).map_err(|e| format!("无法读取 {}：{e}", path.display()))?;
        if source == dest {
            return Err(format!(
                "输出位置与输入文件 {} 相同，请另选位置",
                path.display()
            ));
        }
    }
    Ok(())
}

/// Internal callers may supply an existing private staging file.
pub fn merge(inputs: &[MergeInput], output: &Path) -> Result<Option<String>, String> {
    let (temp, warning) = stage_merge(inputs, output, false, &[])?;
    temp.persist(output)
        .map_err(|e| format!("无法保存 {}：{}", output.display(), e.error))?;
    Ok(warning)
}

/// Retry only the atomic publish step if another task takes a name.
fn publish_numbered(mut temp: NamedTempFile, output: &Path) -> Result<PathBuf, String> {
    let stem = output.file_stem().ok_or("无法取得输出文件名")?;
    let mut path = output.to_owned();
    for number in 1..=100_000 {
        if number > 1 {
            let mut name = stem.to_owned();
            name.push(format!(" ({number})"));
            if let Some(extension) = output.extension() {
                name.push(".");
                name.push(extension);
            }
            path.set_file_name(name);
        }
        match temp.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists => temp = e.file,
            Err(e) => return Err(format!("无法保存 {}：{}", path.display(), e.error)),
        }
    }
    Err("目录中同名文件过多。".into())
}

fn stage_merge(
    inputs: &[MergeInput],
    output: &Path,
    collate: bool,
    reverse: &[bool],
) -> Result<(NamedTempFile, Option<String>), String> {
    if inputs.is_empty() {
        return Err("请先添加要合并的 PDF 文件".into());
    }
    if output.file_name().is_none() {
        return Err("请选择输出文件".into());
    }
    protect_output(output, inputs.iter().map(|input| input.path.as_path()))?;
    let mut command = qpdf_command()?;
    #[cfg(windows)]
    let mut aliases = None;
    let mut range_files = Vec::new();
    // Alternating pages from many different PDFs can exceed Windows' command
    // line limit even when no individual range is large. Use one response file.
    #[cfg(windows)]
    let mut many_files = if inputs
        .iter()
        .map(|i| i.path.as_os_str().len() + i.pages.len() + 12)
        .sum::<usize>()
        > 14_000
    {
        Some(NamedTempFile::new().map_err(|e| format!("无法创建临时参数文件：{e}"))?)
    } else {
        None
    };
    if collate {
        command.arg("--collate");
    }
    command.args(["--empty", "--pages"]);
    for (index, input) in inputs.iter().enumerate() {
        let path = &input.path;
        let pages = page_range(&input.pages)
            .map_err(|e| format!("第 {} 项（{}）：{e}", index + 1, path.display()))?;
        let pages = if reverse.get(index).copied().unwrap_or_default() {
            // Reverse both the order of selected spans and the direction within each span.
            Cow::Owned(
                pages
                    .split(',')
                    .rev()
                    .map(|part| {
                        if let Some((a, b)) = part.split_once('-') {
                            format!("{b}-{a}")
                        } else {
                            part.to_owned()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(","),
            )
        } else {
            pages
        };
        // Absolute paths cannot be mistaken for qpdf options or @argument files.
        let path = std::path::absolute(path)
            .map_err(|e| format!("无法解析输入路径 {}：{e}", path.display()))?;
        #[cfg(windows)]
        let path = windows_input(path, index, &mut aliases, &mut command)
            .map_err(|e| format!("无法读取输入文件 {}：{e}", input.path.display()))?;
        #[cfg(windows)]
        if let Some(file) = many_files.as_mut() {
            let name = path
                .to_str()
                .filter(|p| !p.contains(['\r', '\n']))
                .ok_or("文件路径不能包含换行")?;
            writeln!(file, "{name}\n{pages}").map_err(|e| format!("无法写入临时参数文件：{e}"))?;
            continue;
        }
        command.arg(path);
        // A short formula can expand past the Windows command-line limit.
        if pages.len() > 16_384 {
            let mut file =
                NamedTempFile::new().map_err(|e| format!("无法创建选页参数文件：{e}"))?;
            writeln!(file, "{pages}").map_err(|e| format!("无法写入选页参数：{e}"))?;
            let mut arg = std::ffi::OsString::from("@");
            arg.push(file.path());
            command.arg(arg);
            range_files.push(file);
        } else {
            command.arg(pages.as_ref());
        }
    }
    #[cfg(windows)]
    if let Some(file) = many_files.as_ref() {
        let mut arg = std::ffi::OsString::from("@");
        arg.push(file.path());
        command.arg(arg);
    }
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = NamedTempFile::new_in(parent)
        .map_err(|e| format!("无法在 {} 创建临时文件：{e}", parent.display()))?;
    // Stream the PDF into the open file, not a Rust buffer or the user's destination.
    let writer = temp
        .as_file()
        .try_clone()
        .map_err(|e| format!("无法写入临时文件：{e}"))?;
    let result = command
        .args(["--", "-"])
        .stdout(writer)
        .output()
        .map_err(|e| {
            format!(
                "无法运行随程序提供的 qpdf（{}）：{e}",
                command.get_program().to_string_lossy()
            )
        })?;
    let detail = String::from_utf8_lossy(&result.stderr);
    let detail = detail.trim();
    let warning = match result.status.code() {
        Some(0) => None,
        Some(3) if detail.is_empty() => Some("qpdf 已生成文件，但报告了警告".into()),
        Some(3) => Some(format!("qpdf 警告：{detail}")),
        _ if detail.is_empty() => return Err(format!("qpdf 合并失败（{}）", result.status)),
        _ => return Err(format!("qpdf 合并失败（{}）：{detail}", result.status)),
    };
    Ok((temp, warning))
}

// qpdf's Windows CLI converts wide arguments to UTF-8 internally. NTFS names can
// contain unpaired UTF-16 surrogates. Give just those inputs an ASCII alias; keep
// it relative so even a non-Unicode Windows temp directory works as the child cwd.
#[cfg(windows)]
fn windows_input(
    path: PathBuf,
    index: usize,
    aliases: &mut Option<tempfile::TempDir>,
    command: &mut Command,
) -> std::io::Result<PathBuf> {
    use std::{fs, io};

    if path.to_str().is_some() {
        return Ok(path);
    }
    let dir = match aliases {
        Some(dir) => dir,
        None => {
            let dir = tempfile::tempdir()?;
            command.current_dir(dir.path());
            aliases.insert(dir)
        }
    };
    let name = PathBuf::from(format!("input-{index}.pdf"));
    let alias = dir.path().join(&name);
    let source = fs::canonicalize(path)?;
    // Don't hard-link read-only files: deleting such a link on Windows would
    // require changing the source's attributes. A copy also works across volumes.
    if fs::metadata(&source)?.permissions().readonly() || fs::hard_link(&source, &alias).is_err() {
        io::copy(
            &mut fs::File::open(source)?,
            &mut fs::File::create_new(alias)?,
        )?;
    }
    Ok(name)
}
#[cfg(test)]
mod tests;
