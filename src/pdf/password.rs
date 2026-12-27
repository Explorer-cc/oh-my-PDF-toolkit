use std::{
    fs,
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
    let mut child = command
        .arg("@-")
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法运行 qpdf：{e}"))?;
    let written = child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(options.as_bytes());
    let result = child
        .wait_with_output()
        .map_err(|e| format!("无法等候 qpdf：{e}"))?;
    written.map_err(|e| format!("无法向 qpdf 发送操作参数：{e}"))?;
    Ok(result)
}

fn authorize(
    op: Operation,
    directory: &Path,
    password_option: &str,
    password_len: usize,
) -> Result<(), String> {
    let mut command = qpdf_command()?;
    command.current_dir(directory).arg("source.pdf");
    match op {
        Operation::Add => {
            // This probe needs no credential, even when opening the document requires one.
            let result = command
                .arg("--is-encrypted")
                .output()
                .map_err(|e| format!("无法运行 qpdf：{e}"))?;
            match result.status.code() {
                Some(0) => Err("这个 PDF 已加密，请先使用移除密码功能".into()),
                Some(2) if result.stderr.is_empty() => Ok(()),
                _ => Err("无法检查 PDF 的加密状态".into()),
            }
        }
        Operation::Remove => {
            command
                .args([
                    "--json=2",
                    "--json-key=encrypt",
                    "--suppress-password-recovery",
                ])
                .stdout(Stdio::piped());
            let result = invoke(&mut command, password_option)?;
            if !matches!(result.status.code(), Some(0 | 3)) {
                return Err("密码不正确，或无法读取这个 PDF".into());
            }
            let info: Value =
                serde_json::from_slice(&result.stdout).map_err(|_| "无法读取 PDF 的加密信息")?;
            let info = &info["encrypt"];
            match info["encrypted"].as_bool() {
                Some(false) => return Err("这个 PDF 未加密，没有可移除的密码".into()),
                Some(true) => (),
                None => return Err("无法确认 PDF 的加密状态".into()),
            }
            if info["ownerpasswordmatched"] != true && info["userpasswordmatched"] != true {
                return Err("密码不正确".into());
            }
            let revision = info["parameters"]["R"]
                .as_u64()
                .ok_or("无法确认 PDF 的加密版本")?;
            if revision <= 4 && password_len > 32 {
                return Err("此旧版 PDF 的密码不能超过 32 字节".into());
            }
            Ok(())
        }
    }
}

#[derive(Default)]
pub(crate) struct Settings {
    pub owner: String,
    pub restrict_print: bool,
    pub restrict_copy: bool,
    pub restrict_edit: bool,
    pub restrict_annotate: bool,
}
impl Settings {
    fn encryption(&self, password: &str) -> Result<String, String> {
        validate_password(password)?;
        let owner = if self.owner.is_empty() {
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes).map_err(|_| "无法生成权限密码")?;
            bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
        } else {
            validate_password(&self.owner)?;
            if self.owner == password {
                return Err("请为权限密码和打开密码设置不同的值。".into());
            }
            self.owner.clone()
        };
        let yn = |disabled| if disabled { "n" } else { "y" };
        Ok(format!(
            "--encrypt\n--user-password={password}\n--owner-password={owner}\n--bits=256\n--print={}\n--extract={}\n--assemble={}\n--modify-other={}\n--form={}\n--annotate={}\n--\n",
            if self.restrict_print { "none" } else { "full" },
            yn(self.restrict_copy),
            yn(self.restrict_edit),
            yn(self.restrict_edit),
            yn(self.restrict_edit),
            yn(self.restrict_annotate)
        ))
    }
}

pub(crate) fn inspect(source: &Path, password: &str) -> Result<String, String> {
    let dir = super::source_snapshot(source)?;
    let mut command = qpdf_command()?;
    command.current_dir(dir.path()).arg("source.pdf");
    if password.is_empty() {
        let result = command
            .arg("--requires-password")
            .output()
            .map_err(|_| "无法读取加密状态")?;
        match result.status.code() {
            Some(0) => return Ok("设有打开密码，输入已知密码后可检查权限".into()),
            Some(2) if result.stderr.is_empty() => return Ok("未加密".into()),
            Some(3) => {}
            _ => return Err("无法确认加密状态".into()),
        }
    } else {
        validate_password(password)?;
    }
    let mut command = qpdf_command()?;
    command
        .current_dir(dir.path())
        .args([
            "source.pdf",
            "--json=2",
            "--json-key=encrypt",
            "--suppress-password-recovery",
        ])
        .stdout(Stdio::piped());
    let result = invoke(&mut command, &format!("--password={password}\n"))?;
    if !matches!(result.status.code(), Some(0 | 3)) {
        return Err("密码不匹配或文档无法读取".into());
    }
    let json: Value = serde_json::from_slice(&result.stdout).map_err(|_| "无法读取权限")?;
    let info = &json["encrypt"];
    if info["encrypted"] == false {
        return Ok("未加密".into());
    }
    if info["encrypted"] != true {
        return Err("无法确认权限".into());
    }
    let label = if password.is_empty() {
        "仅权限密码"
    } else {
        "已加密"
    };
    let flags = &info["capabilities"];
    let mut blocked = vec![];
    for (flag, name) in [
        ("printhigh", "高清打印"),
        ("extract", "复制"),
        ("modifyother", "编辑"),
        ("modifyannotations", "批注"),
    ] {
        if flags[flag] == false {
            blocked.push(if flag == "printhigh" && flags["printlow"] == false {
                "打印"
            } else {
                name
            });
        }
    }
    Ok(if blocked.is_empty() {
        format!("{label}，无额外限制")
    } else {
        format!("{label}，限制{}", blocked.join("、"))
    })
}

#[cfg(test)]
pub(crate) fn execute(
    op: Operation,
    source: &Path,
    output: &Path,
    password: &str,
) -> Result<Option<String>, String> {
    match op {
        Operation::Add => save(source, output, None, Some((password, &Settings::default()))),
        Operation::Remove => save(source, output, Some(password), None),
    }
}

// Supplying both credentials changes passwords in one rewrite without staging an unencrypted file.
pub(crate) fn save(
    source: &Path,
    output: &Path,
    known: Option<&str>,
    new: Option<(&str, &Settings)>,
) -> Result<Option<String>, String> {
    if let Some(password) = known {
        validate_password(password)?;
    }
    if known.is_none() && new.is_none() {
        return Err("未提供密码".into());
    }
    let encryption = new
        .map(|(password, settings)| settings.encryption(password))
        .transpose()?;
    protect_output(output, [source])?;
    match fs::symlink_metadata(output) {
        Ok(_) => return Err("目标已存在，请另选位置".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(format!("无法检查输出位置：{e}")),
    }

    let directory = super::source_snapshot(source)?;
    let mut options = known
        .map(|s| format!("--password={s}\n"))
        .unwrap_or_default();
    authorize(
        if known.is_some() {
            Operation::Remove
        } else {
            Operation::Add
        },
        directory.path(),
        &options,
        known.map_or(0, str::len),
    )?;

    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staged = NamedTempFile::new_in(parent).map_err(|e| format!("无法创建临时输出文件：{e}"))?;
    let writer = staged
        .as_file()
        .try_clone()
        .map_err(|e| format!("无法写入临时输出文件：{e}"))?;
    let mut command = qpdf_command()?;
    command
        .current_dir(directory.path())
        .args(["source.pdf", "-"])
        .stdout(writer);
    if known.is_some() {
        command.arg("--suppress-password-recovery");
    }
    if let Some(encryption) = encryption {
        options.push_str(&encryption);
    } else {
        command.arg("--decrypt");
    }
    let result = invoke(&mut command, &options)?;
    let warning = match result.status.code() {
        Some(0) => None,
        Some(3) => Some("qpdf 已生成文件，但报告了警告。请检查输出文件。".into()),
        _ => return Err("qpdf 未能处理这个 PDF，未保存输出文件".into()),
    };
    staged
        .persist_noclobber(output)
        .map_err(|e| format!("无法保存输出文件：{}", e.error))?;
    Ok(warning)
}

#[cfg(test)]
#[path = "password_tests.rs"]
mod tests;
