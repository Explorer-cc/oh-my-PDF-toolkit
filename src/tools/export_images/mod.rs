use std::{cell::RefCell, fs::OpenOptions, io::{BufWriter, Write}, path::{Path, PathBuf}, rc::Rc};

use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use rfd::FileDialog;
use slint::ComponentHandle;

use crate::{AppWindow, ExportImagesState, jobs, pdf::render::Document};

const RESOLUTIONS: [u32; 3] = [96, 150, 300];

fn export(input: &Path, directory: &Path, dpi: u32) -> Result<(PathBuf, usize), String> {
    let doc = Document::open(input)?;
    let count = doc.len();
    if count == 0 { return Err("PDF 中没有页面".into()); }
    // An exclusive subdirectory keeps repeated/concurrent exports separate.
    // Use bounded, filesystem-safe names even for very long native input names.
    let batch = tempfile::Builder::new().prefix("PDF-PNG-").tempdir_in(directory)
        .map_err(|e| format!("无法在 {} 创建图片目录：{e}", directory.display()))?;
    let digits = count.to_string().len().max(4);
    for index in 0..count {
        let number = index + 1;
        let result = (|| -> Result<(), String> {
            let image = doc.render_at_dpi(index, dpi)?;
            let path = batch.path().join(format!("page-{number:0digits$}.png"));
            let file = OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| e.to_string())?;
            let mut writer = BufWriter::new(file);
            PngEncoder::new(&mut writer).write_image(image.as_raw(), image.width(), image.height(), ExtendedColorType::Rgb8)
                .map_err(|e| e.to_string())?;
            writer.flush().map_err(|e| e.to_string())
        })();
        if let Err(error) = result {
            let message = format!("第 {number} 页导出失败：{error}");
            return Err(match batch.close() {
                Ok(()) => message,
                Err(e) => format!("{message}\n无法清理未完成的图片目录：{e}"),
            });
        }
    }
    Ok((batch.keep(), count))
}

#[derive(Default)]
struct Draft { source: Option<PathBuf>, directory: Option<PathBuf> }

pub(crate) fn bind(window: &AppWindow) {
    let draft = Rc::new(RefCell::new(Draft::default()));
    let state = window.global::<ExportImagesState>();
    for is_source in [true, false] {
        let draft = draft.clone();
        let weak = window.as_weak();
        let choose = move || {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<ExportImagesState>();
            if state.get_running() { return; }
            let path = if is_source {
                FileDialog::new().add_filter("PDF 文档", &["pdf"]).pick_file()
            } else {
                let draft = draft.borrow();
                let mut dialog = FileDialog::new().set_title("选择图片保存目录");
                if let Some(dir) = draft.directory.as_deref().or_else(|| draft.source.as_deref().and_then(Path::parent)) {
                    dialog = dialog.set_directory(dir);
                }
                dialog.pick_folder()
            };
            let Some(path) = path else { return };
            let display = path.to_string_lossy().as_ref().into();
            if is_source {
                state.set_source(display);
                draft.borrow_mut().source = Some(path);
            } else {
                state.set_directory(display);
                draft.borrow_mut().directory = Some(path);
            }
            state.set_message(Default::default());
        };
        if is_source { state.on_choose_source(choose); } else { state.on_choose_directory(choose); }
    }
    let weak = window.as_weak();
    state.on_submit(move || {
        let Some(win) = weak.upgrade() else { return };
        let state = win.global::<ExportImagesState>();
        if state.get_running() { return; }
        let draft = draft.borrow();
        let (Some(input), Some(dir)) = (draft.source.clone(), draft.directory.clone()) else { return };
        let Some(&dpi) = RESOLUTIONS.get(state.get_resolution() as usize) else { return };
        state.set_running(true);
        state.set_message(Default::default());
        if let Err(e) = jobs::run(win.as_weak(), move || export(&input, &dir, dpi), |win, result| {
            let state = win.global::<ExportImagesState>();
            state.set_running(false);
            state.set_failed(result.is_err());
            state.set_message(match result {
                Ok((path, count)) => format!("已导出 {count} 张 PNG 图片。\n{}", path.display()).into(),
                Err(e) => e.into(),
            });
        }) {
            state.set_running(false); state.set_failed(true);
            state.set_message(format!("无法启动导出：{e}").into());
        }
    });
}

#[cfg(test)]
mod tests;
