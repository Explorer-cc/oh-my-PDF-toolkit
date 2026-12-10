use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::{Availability, Kind};

pub(super) fn detect() -> Result<Availability, String> {
    let result = run_script(include_str!("mac/detect.applescript"), &[], 10)?;
    let bits = match result.trim_ascii() {
        b"0" => 0,
        b"1" => 1,
        b"2" => 2,
        b"3" => 3,
        _ => return Err("无法读取 macOS 返回的 Office 安装状态".into()),
    };
    Ok(Availability {
        word: bits & 1 != 0,
        powerpoint: bits & 2 != 0,
    })
}

pub(super) fn export(kind: Kind, source: &Path, target: &Path) -> Result<(), String> {
    // Compile only the dictionary installed for the requested file type.
    let (app, script) = match kind {
        Kind::Word => (
            "Microsoft Word",
            concat!(include_str!("mac/export.applescript"), include_str!("mac/word.applescript")),
        ),
        Kind::PowerPoint => (
            "Microsoft PowerPoint",
            concat!(include_str!("mac/export.applescript"), include_str!("mac/powerpoint.applescript")),
        ),
    };
    run_script(script, &[source, target], 240)
        .map(|_| ())
        .map_err(|error| format!("{app}：{error}"))
}

fn run_script(script: &str, paths: &[&Path], seconds: u64) -> Result<Vec<u8>, String> {
    let mut child = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .args(paths)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动 macOS 自动化脚本：{e}"))?;
    // Apple event timeouts don't cover dictionary loading or a stalled permission prompt.
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        let error = match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            Ok(None) => "等待 macOS 自动化脚本超时，请检查 Office 是否有待处理的对话框".into(),
            Err(e) => format!("无法读取 macOS 自动化脚本状态：{e}"),
        };
        // The helper is ours; the Office process may contain the user's documents.
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("无法读取 macOS 自动化脚本结果：{e}"))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let message = String::from_utf8_lossy(&output.stderr);
    let message = message.trim();
    if message.ends_with("(-1743)") || message.ends_with("(-1744)") {
        Err("没有自动化权限。请在「系统设置」→「隐私与安全性」→「自动化」中允许本工具控制此应用，然后重试。".into())
    } else if message.ends_with("(-1712)") {
        Err("等待应用响应超时，请检查是否有待处理的对话框。".into())
    } else if message.is_empty() {
        Err(format!("macOS 自动化脚本异常退出（{}）", output.status))
    } else {
        Err(message.to_owned())
    }
}
