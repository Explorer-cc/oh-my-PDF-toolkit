use crate::{
    AppWindow, ExportImagesState, ExportThumb, jobs,
    pdf::{self, render::Document},
};
use rfd::FileDialog;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, VecModel};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    fs::File,
    path::{Path, PathBuf},
    rc::Rc,
};

mod encode;
use encode::Format;

#[cfg(test)]
fn export(input: &Path, directory: &Path, dpi: u32) -> Result<(PathBuf, usize), String> {
    batch(input, directory, Format { dpi, quality: None }, "")
}
fn batch(
    input: &Path,
    directory: &Path,
    format: Format,
    pages: &str,
) -> Result<(PathBuf, usize), String> {
    let doc = Document::open(input)?;
    let selected = pdf::pages(pages, doc.len())?
        .into_iter()
        .collect::<BTreeSet<_>>();
    let folder = tempfile::Builder::new()
        .prefix("PDF-images-")
        .tempdir_in(directory)
        .map_err(|e| format!("无法创建图片目录：{e}"))?;
    let digits = doc.len().to_string().len().max(4);
    for &i in &selected {
        let n = i + 1;
        let name = folder
            .path()
            .join(format!("page-{n:0digits$}.{}", format.extension()));
        let file = File::create_new(name).map_err(|e| e.to_string())?;
        format
            .encode(&doc, i, file)
            .map_err(|e| format!("第 {n} 页导出失败：{e}"))?;
    }
    Ok((folder.keep(), selected.len()))
}

fn show_error(state: &ExportImagesState<'_>, error: String) {
    state.set_running(false);
    state.set_failed(true);
    state.set_message(error.into());
}

fn preview(win: &AppWindow, path: PathBuf, sheet: usize) {
    let state = win.global::<ExportImagesState>();
    let requested = state.get_pages().to_string();
    state.set_running(true);
    let work = move || {
        let doc = Document::open(&path)?;
        let selected = pdf::pages(&requested, doc.len())?
            .into_iter()
            .collect::<BTreeSet<_>>();
        let mut images = vec![];
        for index in (sheet * 8..doc.len()).take(8) {
            let (w, h) = doc.size(index)?;
            let ratio = (210. / w).min(160. / h);
            let rgb = doc.render(
                index,
                (w * ratio).round().max(1.) as u32,
                (h * ratio).round().max(1.) as u32,
            )?;
            images.push((
                index + 1,
                !requested.trim().is_empty() && selected.contains(&index),
                rgb,
            ));
        }
        Ok::<_, String>((images, doc.len()))
    };
    if let Err(e) = jobs::run(win.as_weak(), work, move |win, result| {
        let state = win.global::<ExportImagesState>();
        state.set_running(false);
        match result {
            Ok((images, len)) => {
                state.set_sheet(sheet as i32);
                state.set_sheets(len.div_ceil(8) as i32);
                state.set_total(len as i32);
                state.set_failed(false);
                state.set_message(format!("共 {len} 页。勾选页面可同步更新页码范围。").into());
                state.set_thumbnails(ModelRc::new(VecModel::from(
                    images
                        .into_iter()
                        .map(|(page, marked, rgb)| {
                            let pixels = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                                rgb.as_raw(),
                                rgb.width(),
                                rgb.height(),
                            );
                            ExportThumb {
                                number: page as i32,
                                bitmap: Image::from_rgb8(pixels),
                                marked,
                            }
                        })
                        .collect::<Vec<_>>(),
                )));
            }
            Err(e) => show_error(&state, e),
        }
    }) {
        show_error(&state, e.to_string())
    }
}

#[derive(Default)]
struct Draft {
    source: Option<PathBuf>,
    directory: Option<PathBuf>,
}

pub(crate) fn bind(window: &AppWindow) {
    let draft = Rc::new(RefCell::new(Draft::default()));
    let state = window.global::<ExportImagesState>();
    state.on_choose_source({
        let weak = window.as_weak();
        let draft = draft.clone();
        move || {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<ExportImagesState>();
            if state.get_running() {
                return;
            }
            if let Some(path) = FileDialog::new()
                .add_filter("PDF 文档", &["pdf"])
                .pick_file()
            {
                state.set_source(path.to_string_lossy().as_ref().into());
                state.set_pages(Default::default());
                state.set_thumbnails(Default::default());
                state.set_sheets(0);
                state.set_sheet(0);
                state.set_total(0);
                draft.borrow_mut().source = Some(path.clone());
                preview(&win, path, 0);
            }
        }
    });
    state.on_choose_directory({
        let weak = window.as_weak();
        let draft = draft.clone();
        move || {
            let Some(win) = weak.upgrade() else { return };
            if let Some(path) = FileDialog::new().pick_folder() {
                win.global::<ExportImagesState>()
                    .set_directory(path.to_string_lossy().as_ref().into());
                draft.borrow_mut().directory = Some(path);
            }
        }
    });
    state.on_preview({
        let weak = window.as_weak();
        let draft = draft.clone();
        move |sheet| {
            let Some(win) = weak.upgrade() else { return };
            if !win.global::<ExportImagesState>().get_running()
                && sheet >= 0
                && let Some(path) = draft.borrow().source.clone()
            {
                preview(&win, path, sheet as usize);
            }
        }
    });
    state.on_toggle({
        let weak = window.as_weak();
        move |page| {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<ExportImagesState>();
            let mut numbers = if state.get_pages().trim().is_empty() {
                BTreeSet::new()
            } else {
                match pdf::pages(state.get_pages().as_str(), state.get_total() as usize) {
                    Ok(v) => v.into_iter().map(|i| i as i32 + 1).collect(),
                    Err(e) => return show_error(&state, e),
                }
            };
            if !numbers.insert(page) {
                numbers.remove(&page);
            }
            let items = state.get_thumbnails();
            for (i, mut thumb) in items.iter().enumerate() {
                thumb.marked = numbers.contains(&thumb.number);
                items.set_row_data(i, thumb);
            }
            state.set_pages(
                numbers
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
                    .into(),
            );
            state.set_message(if numbers.is_empty() {
                "未指定页码，导出全部页面。".into()
            } else {
                format!("已选择 {} 页。", numbers.len()).into()
            });
        }
    });
    let weak = window.as_weak();
    state.on_submit(move |single| {
        let Some(win) = weak.upgrade() else { return };
        let state = win.global::<ExportImagesState>();
        let Some(input) = draft.borrow().source.clone() else {
            return;
        };
        if state.get_running() {
            return;
        }
        let dpi = [
            96,
            150,
            300,
            600,
            1200,
            state.get_custom().clamp(1, 1200) as u32,
        ][state.get_resolution().clamp(0, 5) as usize];
        let format = Format {
            dpi,
            quality: (state.get_format() == 1).then_some(state.get_quality().clamp(1, 100) as u8),
        };
        let ext = format.extension();
        let output = if single > 0 {
            FileDialog::new()
                .add_filter(ext, &[ext])
                .set_file_name(format!("page-{single:04}.{ext}"))
                .save_file()
        } else {
            draft.borrow().directory.clone()
        };
        let Some(output) = output else { return };
        let pages = state.get_pages().to_string();
        state.set_running(true);
        let work = move || {
            if single > 0 {
                let staged =
                    tempfile::NamedTempFile::new_in(output.parent().unwrap_or(Path::new(".")))
                        .map_err(|e| e.to_string())?;
                let doc = Document::open(&input)?;
                format
                    .encode(&doc, (single - 1) as usize, staged.as_file())
                    .map_err(|e| format!("保存失败：{e}"))?;
                staged
                    .persist_noclobber(&output)
                    .map_err(|e| format!("保存失败，请选择新文件名：{}", e.error))?;
                Ok::<_, String>((output, 1))
            } else {
                batch(&input, &output, format, &pages)
            }
        };
        if let Err(e) = jobs::run(win.as_weak(), work, move |win, result| {
            let state = win.global::<ExportImagesState>();
            state.set_running(false);
            match result {
                Ok((out, count)) => {
                    state.set_failed(false);
                    state.set_message(
                        format!("已保存 {count} 张 {ext} 图片。{}", out.display()).into(),
                    )
                }
                Err(e) => show_error(&state, e),
            }
        }) {
            show_error(&state, e.to_string());
        }
    });
}

#[cfg(test)]
mod tests;
