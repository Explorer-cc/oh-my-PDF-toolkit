use std::{cell::RefCell, fmt::Write as _, path::{Path, PathBuf}, rc::Rc};

use image::RgbImage;
use rfd::FileDialog;
use slint::ComponentHandle;
use tempfile::NamedTempFile;

use crate::{AppWindow, BlankState, jobs, pdf::{self, MergeInput, render::Document}};

fn is_blank(image: &RgbImage) -> bool {
    // white / total >= 99 / 100 iff nonwhite <= floor(total / 100).
    let allowed = image.as_raw().len() / 3 / 100;
    image.pixels().filter(|p| p.0.iter().any(|&c| c < 250)).nth(allowed).is_none()
}

fn append_range(s: &mut String, first: usize, last: usize) {
    if !s.is_empty() { s.push(','); }
    write!(s, "{first}").unwrap();
    if first != last { write!(s, "-{last}").unwrap(); }
}

struct Report {
    removed: String,
    kept: usize,
    warning: Option<String>,
}

fn remove_blank(input: &Path, output: &Path) -> Result<Report, String> {
    pdf::protect_output(output, [input])?;
    let document = Document::open(input)?;
    let count = document.len();
    if count == 0 { return Err("PDF 中没有页面".into()); }
    let mut removed = String::new();
    let mut pages = String::new();
    let mut kept = 0;
    let mut run_start = 1;
    let mut previous = false;
    for index in 0..count {
        let image = document.render_at_dpi(index, 144)
            .map_err(|e| format!("无法检测第 {} 页：{e}", index + 1))?;
        let blank = is_blank(&image);
        if index > 0 && blank != previous {
            append_range(if previous { &mut removed } else { &mut pages }, run_start, index);
            run_start = index + 1;
        }
        kept += usize::from(!blank);
        previous = blank;
    }
    drop(document);
    append_range(if previous { &mut removed } else { &mut pages }, run_start, count);
    let mut report = Report { removed, kept, warning: None };
    if kept == 0 { return Ok(report); }

    // qpdf replaces its destination. Give it a private path, then publish once
    // without clobbering even a file created while scanning the PDF.
    let dir = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let staged = NamedTempFile::new_in(dir).map_err(|e| format!("无法在输出目录创建文件：{e}"))?.into_temp_path();
    report.warning = pdf::merge(&[MergeInput { path: input.into(), pages }], &staged)?;
    staged.persist_noclobber(output).map_err(|e| format!("无法另存为 {}（不会覆盖已有文件）：{}", output.display(), e.error))?;
    Ok(report)
}

#[derive(Default)]
struct Draft { source: Option<PathBuf>, destination: Option<PathBuf> }

pub(crate) fn bind(window: &AppWindow) {
    let draft = Rc::new(RefCell::new(Draft::default()));
    let state = window.global::<BlankState>();
    state.on_choose_source({
        let draft = draft.clone();
        let weak = window.as_weak();
        move || {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<BlankState>();
            if state.get_running() { return; }
            let Some(path) = FileDialog::new().add_filter("PDF 文档", &["pdf"]).pick_file() else { return };
            state.set_source(path.to_string_lossy().as_ref().into());
            state.set_message(Default::default());
            draft.borrow_mut().source = Some(path);
        }
    });
    state.on_choose_destination({
        let draft = draft.clone();
        let weak = window.as_weak();
        move || {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<BlankState>();
            if state.get_running() { return; }
            let mut picker = FileDialog::new().add_filter("PDF 文档", &["pdf"]).set_file_name("去除空白页.pdf");
            let paths = draft.borrow();
            if let Some(dir) = paths.destination.as_ref().or(paths.source.as_ref()).and_then(|p| p.parent()) {
                picker = picker.set_directory(dir);
            }
            drop(paths);
            let Some(path) = picker.save_file() else { return };
            state.set_destination(path.to_string_lossy().as_ref().into());
            state.set_message(Default::default());
            draft.borrow_mut().destination = Some(path);
        }
    });
    let weak = window.as_weak();
    state.on_submit(move || {
        let Some(win) = weak.upgrade() else { return };
        let state = win.global::<BlankState>();
        if state.get_running() { return; }
        let draft = draft.borrow();
        let (Some(input), Some(output)) = (draft.source.clone(), draft.destination.clone()) else { return };
        state.set_message(Default::default());
        state.set_running(true);
        if let Err(e) = jobs::run(win.as_weak(), move || remove_blank(&input, &output), |win, result| {
            let state = win.global::<BlankState>();
            state.set_running(false);
            state.set_failed(result.is_err());
            state.set_message(match result {
                Ok(report) => {
                    let mut msg = if report.kept == 0 {
                        format!("原第 {} 页均为空白页，未生成文件。", report.removed)
                    } else if report.removed.is_empty() {
                        format!("未发现空白页，已另存全部 {} 页。", report.kept)
                    } else {
                        format!("已保留 {} 页。移除的原始页码：{}。", report.kept, report.removed)
                    };
                    if let Some(warning) = report.warning { msg.push('\n'); msg.push_str(&warning); }
                    msg.into()
                }
                Err(e) => e.into(),
            });
        }) {
            state.set_running(false); state.set_failed(true);
            state.set_message(format!("无法启动检测：{e}").into());
        }
    });
}

#[cfg(test)]
mod tests;
