mod engine;

use std::{cell::RefCell, fmt::Write, fs, io::ErrorKind, path::{Path, PathBuf}, rc::Rc, sync::Arc};

use rfd::FileDialog;
use slint::{ComponentHandle, SharedString, VecModel};

use crate::{AppWindow, OfficeState, jobs};
use engine::{Availability, Kind};

#[derive(Default)]
struct Draft {
    paths: Arc<Vec<PathBuf>>,
    directory: Option<PathBuf>,
}

fn clear_message(state: &OfficeState<'_>) {
    state.set_failed(false);
    state.set_message(Default::default());
    state.set_details(Default::default());
}

fn detection_finished(window: AppWindow, result: Result<Availability, String>) {
    let state = window.global::<OfficeState>();
    let available = result.as_ref().copied().unwrap_or_default();
    state.set_word(available.word);
    state.set_powerpoint(available.powerpoint);
    let (title, detail) = match result {
        Err(error) => {
            state.set_failed(true);
            state.set_message("未能完成 Office 检测。".into());
            state.set_details(error.into());
            ("Office 检测失败", "请查看下方的原因，然后重新检测。")
        }
        Ok(a) => match (a.word, a.powerpoint) {
            (true, true) => ("Word 和 PowerPoint 均可用", ""),
            (true, false) => ("仅 Word 可用", "可转换 DOC 和 DOCX；未检测到 PowerPoint。"),
            (false, true) => ("仅 PowerPoint 可用", "可转换 PPT 和 PPTX；未检测到 Word。"),
            (false, false) if cfg!(target_os = "linux") => ("此系统不支持 Office 转 PDF", "Linux 没有 Microsoft Word 或 PowerPoint 桌面版，请在 Windows 或 macOS 上使用。"),
            (false, false) => ("未检测到 Word 或 PowerPoint", "请安装 Microsoft Word 或 PowerPoint 桌面版，然后重新检测。"),
        },
    };
    state.set_detection_title(title.into());
    state.set_detection_detail(detail.into());
    state.set_checked(true);
    state.set_checking(false);
}

fn detect(window: AppWindow) {
    let state = window.global::<OfficeState>();
    if state.get_checking() || state.get_running() { return; }
    state.set_checking(true);
    state.set_detection_title("正在检测本机 Office…".into());
    state.set_detection_detail("".into());
    clear_message(&state);
    if let Err(error) = jobs::run(window.as_weak(), engine::detect, detection_finished) {
        detection_finished(window, Err(format!("无法启动检测任务：{error}")));
    }
}

fn availability(state: &OfficeState<'_>) -> Availability {
    Availability { word: state.get_word(), powerpoint: state.get_powerpoint() }
}

fn required_apps(paths: &[PathBuf], available: Availability) -> Result<Availability, String> {
    let mut required = Availability::default();
    for path in paths {
        let kind = Kind::from_path(path).map_err(|e| format!("{}：{e}", path.display()))?;
        match kind {
            Kind::Word => required.word = true,
            Kind::PowerPoint => required.powerpoint = true,
        }
        if !kind.supported(available) {
            return Err(format!("{}：未检测到转换此文件所需的桌面应用。", path.display()));
        }
    }
    Ok(required)
}

fn choose_files(window: AppWindow, draft: &RefCell<Draft>) {
    let state = window.global::<OfficeState>();
    if !state.get_can_choose() { return; }
    let available = availability(&state);
    let mut dialog = FileDialog::new().set_title("选择要转换的文件");
    dialog = match (available.word, available.powerpoint) {
        (true, true) => dialog.add_filter("Word 文档和 PowerPoint 演示文稿", &["doc", "docx", "ppt", "pptx"]),
        (true, false) => dialog.add_filter("Word 文档", &["doc", "docx"]),
        (false, true) => dialog.add_filter("PowerPoint 演示文稿", &["ppt", "pptx"]),
        (false, false) => return,
    };
    if let Some(dir) = draft.borrow().paths.first().and_then(|p| p.parent()) {
        dialog = dialog.set_directory(dir);
    }
    let Some(paths) = dialog.pick_files() else { return };
    clear_message(&state);
    let required = match required_apps(&paths, available) {
        Ok(required) => required,
        Err(error) => {
            state.set_failed(true);
            state.set_message("选择无效，文件列表未更改。".into());
            state.set_details(error.into());
            return;
        }
    };
    let rows: Vec<SharedString> = paths.iter().map(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let dir = path.parent().unwrap_or_else(|| Path::new(""));
        format!("{name} · {}", dir.display()).into()
    }).collect();
    draft.borrow_mut().paths = Arc::new(paths);
    state.set_files(Rc::new(VecModel::from(rows)).into());
    state.set_needs_word(required.word);
    state.set_needs_powerpoint(required.powerpoint);
}

fn choose_directory(window: AppWindow, draft: &RefCell<Draft>) {
    let state = window.global::<OfficeState>();
    if !state.get_can_choose() { return; }
    let mut dialog = FileDialog::new().set_title("选择 PDF 保存目录");
    {
        let draft = draft.borrow();
        if let Some(dir) = draft.directory.as_deref().or_else(|| draft.paths.first().and_then(|p| p.parent())) {
            dialog = dialog.set_directory(dir);
        }
    }
    let Some(dir) = dialog.pick_folder() else { return };
    state.set_directory(dir.to_string_lossy().as_ref().into());
    draft.borrow_mut().directory = Some(dir);
    clear_message(&state);
}

// Pick a readable name ahead of conversion. The engine publishes without replacing
// the destination even if another writer claims that name after this check.
fn output_path(source: &Path, directory: &Path) -> Result<(PathBuf, bool), String> {
    let name = source.file_name().ok_or("无法取得源文件名")?;
    let stem = source.file_stem().ok_or("无法取得源文件名")?;
    let mut path = directory.join(name).with_extension("pdf");
    let mut number = 1u64;
    loop {
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                number += 1;
                let mut name = stem.to_owned();
                name.push(format!(" ({number}).pdf"));
                path.set_file_name(name);
            }
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok((path, number != 1)),
            Err(e) => return Err(format!("无法检查保存路径 {}：{e}", path.display())),
        }
    }
}

#[derive(Default)]
struct Report { saved: usize, failed: usize, details: String }

fn export(paths: &[PathBuf], directory: &Path, available: Availability) -> Report {
    let mut report = Report::default();
    for source in paths {
        let result = output_path(source, directory).and_then(|(target, numbered)| {
            engine::convert(source, &target, available)?;
            if numbered {
                let _ = writeln!(report.details, "重名文件 {} 已保存为 {}", source.display(), target.display());
            }
            Ok(())
        });
        match result {
            Ok(()) => report.saved += 1,
            Err(e) => {
                report.failed += 1;
                let _ = writeln!(report.details, "{}：{e}", source.display());
            }
        }
    }
    report
}

fn submit(window: AppWindow, draft: &RefCell<Draft>) {
    let state = window.global::<OfficeState>();
    if !state.get_can_export() { return; }
    let draft = draft.borrow();
    let Some(directory) = draft.directory.clone() else { return };
    let paths = Arc::clone(&draft.paths);
    let available = availability(&state);
    clear_message(&state);
    state.set_running(true);
    if let Err(e) = jobs::run(window.as_weak(), move || export(&paths, &directory, available), |win, report| {
        let state = win.global::<OfficeState>();
        state.set_running(false);
        state.set_failed(report.failed > 0);
        let message = if report.failed == 0 {
            format!("已导出 {} 个 PDF。", report.saved)
        } else {
            format!("已导出 {} 个 PDF，{} 个文件未能导出。", report.saved, report.failed)
        };
        state.set_message(message.into());
        state.set_details(report.details.trim_end().into());
    }) {
        state.set_running(false);
        state.set_failed(true);
        state.set_message("无法启动导出任务。".into());
        state.set_details(e.to_string().into());
    }
}

pub(crate) fn bind(window: &AppWindow) {
    let draft = Rc::new(RefCell::new(Draft::default()));
    let state = window.global::<OfficeState>();
    let weak = window.as_weak();
    state.on_detect(move || { if let Some(win) = weak.upgrade() { detect(win); } });
    let weak = window.as_weak();
    state.on_choose_files({ let draft = draft.clone(); move || {
        if let Some(win) = weak.upgrade() { choose_files(win, &draft); }
    } });
    let weak = window.as_weak();
    state.on_choose_directory({ let draft = draft.clone(); move || {
        if let Some(win) = weak.upgrade() { choose_directory(win, &draft); }
    } });
    let weak = window.as_weak();
    state.on_export_pdf(move || { if let Some(win) = weak.upgrade() { submit(win, &draft); } });
}
