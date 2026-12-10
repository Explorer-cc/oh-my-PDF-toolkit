use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
    process::{Command, Output, Stdio},
};

use serde_json::Value;
use tempfile::NamedTempFile;

use super::{protect_output, qpdf_command};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    Add,
    Remove,
}

fn validate_password(password: &str) -> Result<(), String> {
    if password.is_empty() {
        return Err("请输入密码".into());
    }
    if password.chars().any(char::is_control) {
        return Err("密码不能包含换行、制表符或其他控制字符".into());
    }
    if password.len() > 127 {
        return Err("密码按 UTF-8 编码不能超过 127 字节".into());
    }
    Ok(())
}

// @- takes one whole argument per line. Prefixing password values with their option
// name keeps even leading @, --, quotes, and whitespace literal. Never forward qpdf
// diagnostics: parsing errors can quote arguments, and inspection can reveal secrets.
fn invoke(command: &mut Command, options: &str) -> Result<Output, String> {
    let mut child = command.arg("@-").stdin(Stdio::piped()).stderr(Stdio::null()).spawn()
        .map_err(|e| format!("无法运行 qpdf：{e}"))?;
    let written = child.stdin.take().expect("piped stdin").write_all(options.as_bytes());
    let result = child.wait_with_output().map_err(|e| format!("无法等候 qpdf：{e}"))?;
    written.map_err(|e| format!("无法向 qpdf 发送操作参数：{e}"))?;
    Ok(result)
}

fn authorize(op: Operation, directory: &Path, password_option: &str, password_len: usize) -> Result<(), String> {
    let mut command = qpdf_command()?;
    command.current_dir(directory).arg("source.pdf");
    match op {
        Operation::Add => {
            // This probe needs no credential, even when opening the document requires one.
            let result = command.arg("--is-encrypted").output().map_err(|e| format!("无法运行 qpdf：{e}"))?;
            match result.status.code() {
                Some(0) => Err("这个 PDF 已加密，请先使用移除密码功能".into()),
                Some(2) if result.stderr.is_empty() => Ok(()),
                _ => Err("无法检查 PDF 的加密状态".into()),
            }
        }
        Operation::Remove => {
            command.args(["--json=2", "--json-key=encrypt", "--suppress-password-recovery"]).stdout(Stdio::piped());
            let result = invoke(&mut command, password_option)?;
            if !matches!(result.status.code(), Some(0 | 3)) {
                return Err("密码不正确，或无法读取这个 PDF".into());
            }
            let info: Value = serde_json::from_slice(&result.stdout).map_err(|_| "无法读取 PDF 的加密信息")?;
            let info = &info["encrypt"];
            match info["encrypted"].as_bool() {
                Some(false) => return Err("这个 PDF 未加密，没有可移除的密码".into()),
                Some(true) => (),
                None => return Err("无法确认 PDF 的加密状态".into()),
            }
            if info["ownerpasswordmatched"] != true && info["userpasswordmatched"] != true {
                return Err("密码不正确".into());
            }
            let revision = info["parameters"]["R"].as_u64().ok_or("无法确认 PDF 的加密版本")?;
            if revision <= 4 && password_len > 32 {
                return Err("此旧版 PDF 的密码不能超过 32 字节".into());
            }
            Ok(())
        }
    }
}

fn encryption_options(password: &str) -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "无法生成安全的所有者密码")?;
    let mut options = format!("--encrypt\n--user-password={password}\n--owner-password=");
    for byte in bytes {
        use std::fmt::Write as _;
        write!(options, "{byte:02x}").expect("writing to String");
    }
    options.push_str("\n--bits=256\n--\n");
    Ok(options)
}

pub(crate) fn execute(op: Operation, source: &Path, output: &Path, password: &str) -> Result<Option<String>, String> {
    validate_password(password)?;
    protect_output(output, [source])?;
    match fs::symlink_metadata(output) {
        Ok(_) => return Err("目标已存在，请另选位置".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(format!("无法检查输出位置：{e}")),
    }

    // Inspect and transform exactly the same bytes, even if another app replaces the
    // selected path between processes. An ASCII relative name also works on Windows
    // when the source or temporary directory contains unpaired UTF-16 surrogates.
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let directory = builder.prefix("pdf-password-").tempdir().map_err(|e| format!("无法创建临时目录：{e}"))?;
    let mut input = File::open(source).map_err(|e| format!("无法打开输入文件：{e}"))?;
    let mut snapshot = File::create_new(directory.path().join("source.pdf")).map_err(|e| format!("无法创建临时文件：{e}"))?;
    io::copy(&mut input, &mut snapshot).map_err(|e| format!("无法读取输入文件：{e}"))?;
    drop(snapshot);
    let options = match op {
        Operation::Add => String::new(),
        Operation::Remove => format!("--password={password}\n"),
    };
    authorize(op, directory.path(), &options, password.len())?;

    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let staged = NamedTempFile::new_in(parent).map_err(|e| format!("无法创建临时输出文件：{e}"))?;
    let writer = staged.as_file().try_clone().map_err(|e| format!("无法写入临时输出文件：{e}"))?;
    let mut command = qpdf_command()?;
    command.current_dir(directory.path()).args(["source.pdf", "-"]).stdout(writer);
    let options = match op {
        Operation::Add => encryption_options(password)?,
        Operation::Remove => {
            command.args(["--decrypt", "--suppress-password-recovery"]);
            options
        }
    };
    let result = invoke(&mut command, &options)?;
    let warning = match result.status.code() {
        Some(0) => None,
        Some(3) => Some("qpdf 已生成文件，但报告了警告。请检查输出文件。".into()),
        _ => return Err("qpdf 未能处理这个 PDF，未保存输出文件".into()),
    };
    staged.persist_noclobber(output).map_err(|e| format!("无法保存输出文件：{}", e.error))?;
    Ok(warning)
}

#[cfg(test)]
#[path = "password_tests.rs"]
mod tests;
