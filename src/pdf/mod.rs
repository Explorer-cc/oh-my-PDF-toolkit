pub(crate) mod page_ops;
pub(crate) mod raster_pdf;
pub(crate) mod render;

use std::borrow::Cow;
use std::env;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use same_file::Handle;
use tempfile::NamedTempFile;

#[derive(Clone, Debug)]
pub struct MergeInput {
    pub path: PathBuf,
    /// 空白表示全部页面；其余按输入顺序选页，例如 2,5,8-12。
    pub pages: String,
}

fn application_dir() -> Result<PathBuf, String> {
    let exe = env::current_exe().map_err(|e| format!("找不到程序位置：{e}"))?;
    let dir = exe.parent().ok_or("找不到程序目录")?;
    // Cargo puts its test executables in <profile>/deps, one level below the app.
    #[cfg(test)]
    let dir = if dir.ends_with("deps") {
        dir.parent().ok_or("找不到测试程序目录")?
    } else {
        dir
    };
    Ok(dir.to_owned())
}

fn qpdf_command() -> Result<Command, String> {
    let binary = if cfg!(windows) { "qpdf.exe" } else { "qpdf" };
    let command = Command::new(application_dir()?.join("engine").join("bin").join(binary));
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

fn positive_page(s: &str) -> Option<i32> {
    s.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| s.parse().ok())
        .flatten()
        .filter(|&n| n > 0)
}

fn page_range(text: &str) -> Result<Cow<'_, str>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Cow::Borrowed("1-z"));
    }
    let invalid = "页码须为正整数，范围从小到大填写，例如 2,5,8-12";
    let mut range = String::with_capacity(text.len());
    for part in text.split([',', '，']) {
        let mut ends = part.split(['-', '–']);
        let start = ends.next().unwrap_or_default().trim();
        let first = positive_page(start).ok_or(invalid)?;
        if !range.is_empty() {
            range.push(',');
        }
        range.push_str(start.trim_start_matches('0'));
        if let Some(end) = ends.next() {
            let end = end.trim();
            if positive_page(end).ok_or(invalid)? < first || ends.next().is_some() {
                return Err(invalid);
            }
            range.push('-');
            range.push_str(end.trim_start_matches('0'));
        }
    }
    Ok(Cow::Owned(range))
}

/// Expand the same selectors accepted by the structural engine into zero-based indices.
pub(crate) fn pages(text: &str, count: usize) -> Result<Vec<usize>, String> {
    let spec = page_range(text)?;
    if spec == "1-z" {
        return Ok((0..count).collect());
    }
    let mut result = Vec::new();
    for range in spec.split(',') {
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        let parse = |s: &str| s.parse::<usize>().map_err(|_| "无效页码");
        let (first, last) = (parse(first)?, parse(last)?);
        if last > count {
            return Err(format!("文件共 {count} 页，没有第 {last} 页"));
        }
        result.try_reserve(last - first + 1).map_err(|_| "选页范围过大")?;
        result.extend(first - 1..last);
    }
    Ok(result)
}

pub(crate) fn protect_output<'a>(output: &Path, sources: impl IntoIterator<Item = &'a Path>) -> Result<(), String> {
    let dest = match Handle::from_path(output) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("无法检查输出文件 {}：{e}", output.display())),
    };
    for path in sources {
        let source = Handle::from_path(path).map_err(|e| format!("无法读取 {}：{e}", path.display()))?;
        if source == dest {
            return Err(format!("输出位置与输入文件 {} 相同，请另选位置", path.display()));
        }
    }
    Ok(())
}

/// 只在合并成功时替换输出文件。返回的字符串是 qpdf 的警告。
pub fn merge(inputs: &[MergeInput], output: &Path) -> Result<Option<String>, String> {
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
    command.args(["--empty", "--pages"]);
    for (index, input) in inputs.iter().enumerate() {
        let path = &input.path;
        let pages = page_range(&input.pages)
            .map_err(|e| format!("第 {} 项（{}）：{e}", index + 1, path.display()))?;
        // Absolute paths cannot be mistaken for qpdf options or @argument files.
        let path = std::path::absolute(path)
            .map_err(|e| format!("无法解析输入路径 {}：{e}", path.display()))?;
        #[cfg(windows)]
        let path = windows_input(path, index, &mut aliases, &mut command)
            .map_err(|e| format!("无法读取输入文件 {}：{e}", input.path.display()))?;
        command.arg(path).arg(pages.as_ref());
    }
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let temp = NamedTempFile::new_in(parent)
        .map_err(|e| format!("无法在 {} 创建临时文件：{e}", parent.display()))?;
    // Stream the PDF into the open file, not a Rust buffer or the user's destination.
    let writer = temp.as_file().try_clone().map_err(|e| format!("无法写入临时文件：{e}"))?;
    let result = command.args(["--", "-"]).stdout(writer).output()
        .map_err(|e| format!("无法运行随程序提供的 qpdf（{}）：{e}", command.get_program().to_string_lossy()))?;
    let detail = String::from_utf8_lossy(&result.stderr);
    let detail = detail.trim();
    let warning = match result.status.code() {
        Some(0) => None,
        Some(3) if detail.is_empty() => Some("qpdf 已生成文件，但报告了警告".into()),
        Some(3) => Some(format!("qpdf 警告：{detail}")),
        _ if detail.is_empty() => return Err(format!("qpdf 合并失败（{}）", result.status)),
        _ => return Err(format!("qpdf 合并失败（{}）：{detail}", result.status)),
    };
    temp.persist(output).map_err(|e| format!("无法保存 {}：{}", output.display(), e.error))?;
    Ok(warning)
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
        io::copy(&mut fs::File::open(source)?, &mut fs::File::create_new(alias)?)?;
    }
    Ok(name)
}
#[cfg(test)]
mod tests;
