use super::{Availability, Kind};
use std::{
    ffi::c_void,
    fs::File,
    io::{Read, Seek},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WM_CLOSE: u32 = 0x0010;
const POLL: Duration = Duration::from_millis(100);
/// A prompt that ignores Cancel is not one the user can answer for us.
const PROMPT: Duration = Duration::from_secs(5);
const PROMPTED: &str = "Microsoft Office 弹出了要求输入的窗口，例如文件的打开密码。已取消转换，请在 Office 中确认该文件能正常打开后重试。";
// Window messages for the launcher's watch over the Office server it started.

type Window = *mut c_void;

#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowExW(parent: *const c_void, after: *mut c_void, class: *const u16, title: *const u16) -> *mut c_void;
    fn IsWindowVisible(window: Window) -> i32;
    fn GetWindowThreadProcessId(window: Window, process: *mut u32) -> u32;
    fn GetClassNameW(window: Window, class: *mut u16, count: i32) -> i32;
    fn GetWindowTextW(window: Window, title: *mut u16, count: i32) -> i32;
    fn PostMessageW(window: Window, message: u32, wparam: usize, lparam: isize) -> i32;
}

pub(super) fn detect() -> Result<Availability, String> {
    let result = run("detect", None, Duration::from_secs(20))?;
    match result.trim() {
        "0" | "1" | "2" | "3" => Ok(Availability {
            word: matches!(result.trim(), "1" | "3"),
            powerpoint: matches!(result.trim(), "2" | "3"),
        }),
        _ => Err("无法识别 Microsoft Office 检测结果".into()),
    }
}

pub(super) fn export(kind: Kind, source: &Path, target: &Path) -> Result<(), String> {
    let app = match kind {
        Kind::Word => "Word",
        Kind::PowerPoint => "PowerPoint",
    };
    run(app, Some((source, target)), Duration::from_secs(300)).map(|_| ())
}

fn system(program: &str) -> Result<PathBuf, String> {
    let windows = std::env::var_os("SystemRoot").ok_or("找不到 Windows 系统目录")?;
    Ok(PathBuf::from(windows).join("System32").join(program))
}

fn run(mode: &str, paths: Option<(&Path, &Path)>, timeout: Duration) -> Result<String, String> {
    // A file, not a pipe: a stalled COM server or an inherited handle must not block
    // the timeout or a read waiting for EOF. Only the launcher may be terminated.
    let mut log = tempfile::tempfile().map_err(|e| format!("无法创建临时日志：{e}"))?;
    let owner = tempfile::Builder::new().prefix("office-pdf-").tempdir().map_err(|e| format!("无法创建临时目录：{e}"))?;
    let mut command = Command::new(system("WindowsPowerShell\\v1.0\\powershell.exe")?);
    command.creation_flags(CREATE_NO_WINDOW)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-STA", "-Command"])
        .arg("& ([ScriptBlock]::Create($env:OMPDF_OFFICE_SCRIPT))")
        .env("OMPDF_OFFICE_SCRIPT", include_str!("win/office.ps1"))
        .env("OMPDF_OFFICE_MODE", mode)
        .env("OMPDF_OFFICE_OWNER", owner.path().join("server"))
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| format!("无法设置 PowerShell 输出：{e}"))?)
        .stderr(log.try_clone().map_err(|e| format!("无法设置 PowerShell 输出：{e}"))?);
    if let Some((source, target)) = paths {
        command.env("OMPDF_OFFICE_SOURCE", source).env("OMPDF_OFFICE_TARGET", target);
    }
    let mut child = command.spawn().map_err(|e| format!("无法启动 Windows PowerShell：{e}"))?;
    let watched = watch(&mut child, &owner.path().join("server"), Instant::now() + timeout);
    let (status, prompted) = match watched {
        Ok(watched) => watched,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    log.rewind().map_err(|e| format!("无法读取 PowerShell 输出：{e}"))?;
    let mut text = Vec::new();
    log.take(4096).read_to_end(&mut text).map_err(|e| format!("无法读取 PowerShell 输出：{e}"))?;
    let text = String::from_utf8_lossy(&text).trim().to_owned();
    match (status.success(), text.as_str()) {
        (true, _) => Ok(text),
        (false, "") => Err(format!("Windows PowerShell 异常退出：{status}")),
        (false, _) if prompted => Err(PROMPTED.into()),
        (false, _) => Err(text),
    }
}

/// Waits for the launcher while watching the Office server it named. A server that
/// prompts, or stalls out of sight, is ended: it is a private instance holding a copy
/// of one file, and nothing of the user's is open in it.
fn watch(child: &mut Child, owner: &Path, deadline: Instant) -> Result<(ExitStatus, bool), String> {
    let mut prompted = false;
    let mut first_prompt: Option<Instant> = None;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| format!("无法读取 PowerShell 运行状态：{e}"))? {
            return Ok((status, prompted));
        }
        let now = Instant::now();
        if now >= deadline {
            if let Some(server) = started_server(owner).filter(|&server| !matches!(shown(server), Shown::Window)) {
                end(server);
            }
            return Err("Microsoft Office 操作超时。请检查 Office 是否有等待处理的提示，然后重试。".into());
        }
        if let Some(Shown::Prompt(window)) = started_server(owner).map(shown) {
            prompted = true;
            let first = *first_prompt.get_or_insert(now);
            // SAFETY: asks our own call's modal dialog to close.
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            if now.duration_since(first) >= PROMPT {
                if let Some(server) = started_server(owner) {
                    end(server);
                }
                return Err(PROMPTED.into());
            }
        } else {
            first_prompt = None;
        }
        std::thread::sleep(POLL);
    }
}

fn started_server(owner: &Path) -> Option<u32> {
    let mut text = String::new();
    File::open(owner).ok()?.read_to_string(&mut text).ok()?;
    text.trim().parse().ok()
}

enum Shown {
    /// Only its nameless form helper, which Office shows the whole time.
    None,
    /// A modal box, such as a password or sign-in prompt.
    Prompt(Window),
    /// A window someone could be reading or working in.
    Window,
}

fn shown(server: u32) -> Shown {
    let mut shown = Shown::None;
    let mut text = [0u16; 128];
    // SAFETY: a null parent lists top-level windows; each handle is used at once.
    let mut window = unsafe { FindWindowExW(std::ptr::null(), std::ptr::null_mut(), std::ptr::null(), std::ptr::null()) };
    while !window.is_null() {
        let mut process = 0u32;
        // SAFETY: reads the owner of a live window handle.
        unsafe { GetWindowThreadProcessId(window, &mut process) };
        // SAFETY: reads the visibility of a live window handle.
        if process == server && unsafe { IsWindowVisible(window) } != 0 {
            // SAFETY: the buffer is valid for the length passed.
            let class = unsafe { GetClassNameW(window, text.as_mut_ptr(), text.len() as i32) }.max(0) as usize;
            let class = String::from_utf16_lossy(&text[..class.min(text.len() - 1)]);
            if matches!(class.as_str(), "#32770" | "NUIDialog") || class.starts_with("bosa_sdm_") {
                return Shown::Prompt(window);
            }
            // SAFETY: the buffer is valid for the length passed.
            let title = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) }.max(0);
            if title != 0 && !class.starts_with("WindowsForms10.") {
                shown = Shown::Window;
            }
        }
        // SAFETY: asks for the next top-level window.
        window = unsafe { FindWindowExW(std::ptr::null(), window, std::ptr::null(), std::ptr::null()) };
    }
    shown
}

fn end(server: u32) {
    let Ok(mut command) = system("taskkill.exe").map(Command::new) else { return };
    let number = server.to_string();
    command.creation_flags(CREATE_NO_WINDOW)
        .args(["/PID", &number, "/F"])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Ok(mut child) = command.spawn() {
        let _ = child.wait();
    }
}
