use std::{path::PathBuf, sync::{Arc, Mutex}};

use rfd::FileDialog;
use slint::{ComponentHandle, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer};

use crate::{AppWindow, BlankState, BlankThumb, jobs};

mod detection;
use detection::{Plan, save, scan, thumbnails};

fn clear_preview(state: &BlankState<'_>) {
    state.set_can_save(false);
    state.set_preview_summary(Default::default());
    state.set_thumbnails(ModelRc::default());
    state.set_sheet(0);
    state.set_sheet_count(0);
    state.set_message(Default::default());
    state.set_failed(false);
}

fn display_sheet(state: &BlankState<'_>, images: Vec<(i32, image::RgbImage)>, sheet: i32, size: i32, count: usize) {
    let tiles = images.into_iter().map(|(number, rgb)| {
        let pixels = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(rgb.as_raw(), rgb.width(), rgb.height());
        BlankThumb { number, bitmap: Image::from_rgb8(pixels) }
    }).collect::<Vec<_>>();
    state.set_thumbnails(ModelRc::new(slint::VecModel::from(tiles)));
    state.set_sheet(sheet);
    state.set_page_size(size);
    state.set_sheet_count(count.div_ceil(size as usize) as i32);
}

#[derive(Default)]
struct Draft {
    source: Option<PathBuf>,
    destination: Option<PathBuf>,
    plan: Option<Arc<Plan>>,
}

pub(crate) fn bind(window: &AppWindow) {
    let draft = Arc::new(Mutex::new(Draft::default()));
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
            clear_preview(&state);
            let mut draft = draft.lock().unwrap();
            draft.source = Some(path);
            draft.plan = None;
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
            let paths = draft.lock().unwrap();
            if let Some(dir) = paths.destination.as_ref().or(paths.source.as_ref()).and_then(|p| p.parent()) {
                picker = picker.set_directory(dir);
            }
            drop(paths);
            let Some(path) = picker.save_file() else { return };
            state.set_destination(path.to_string_lossy().as_ref().into());
            state.set_message(Default::default());
            draft.lock().unwrap().destination = Some(path);
        }
    });
    state.on_invalidate({
        let draft = draft.clone();
        let weak = window.as_weak();
        move || {
            if let Some(win) = weak.upgrade() {
                clear_preview(&win.global::<BlankState>());
                draft.lock().unwrap().plan = None;
            }
        }
    });
    state.on_preview({
        let draft = draft.clone();
        let weak = window.as_weak();
        move || {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<BlankState>();
            if state.get_running() { return; }
            let Some(input) = draft.lock().unwrap().source.clone() else { return };
            let Ok(threshold) = u8::try_from(state.get_threshold()) else { return };
            let size = state.get_page_size();
            clear_preview(&state);
            draft.lock().unwrap().plan = None;
            state.set_running(true);
            let draft = draft.clone();
            if let Err(e) = jobs::run(win.as_weak(), move || {
                let plan = scan(&input, threshold)?;
                let images = thumbnails(&plan, 0, size as usize)?;
                Ok::<_, String>((plan, images))
            }, move |win, result| {
                let state = win.global::<BlankState>();
                state.set_running(false);
                match result {
                    Ok((plan, images)) => {
                        let mut summary = format!("共 {} 页，预计删除 {} 页，保留 {} 页。", plan.total, plan.total - plan.kept, plan.kept);
                        if plan.kept == 0 { summary.push_str("全部达标，不生成空文件。"); }
                        state.set_preview_summary(summary.into());
                        display_sheet(&state, images, 0, size, plan.removed.len());
                        state.set_can_save(plan.kept > 0);
                        draft.lock().unwrap().plan = Some(Arc::new(plan));
                    }
                    Err(e) => { state.set_failed(true); state.set_message(e.into()); }
                }
            }) {
                state.set_running(false); state.set_failed(true);
                state.set_message(format!("无法启动预览：{e}").into());
            }
        }
    });
    state.on_show_sheet({
        let draft = draft.clone();
        let weak = window.as_weak();
        move |sheet, size| {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<BlankState>();
            if state.get_running() || !matches!(size, 8 | 12) || sheet < 0 { return; }
            let Some(plan) = draft.lock().unwrap().plan.clone() else { state.set_page_size(size); return };
            let count = plan.removed.len();
            if count == 0 { state.set_page_size(size); return; }
            if sheet as usize >= count.div_ceil(size as usize) { return; }
            state.set_running(true);
            state.set_message(Default::default());
            let draft = draft.clone();
            if let Err(e) = jobs::run(win.as_weak(), move || thumbnails(&plan, sheet as usize, size as usize), move |win, result| {
                let state = win.global::<BlankState>();
                state.set_running(false);
                match result {
                    Ok(images) => display_sheet(&state, images, sheet, size, count),
                    Err(e) => {
                        clear_preview(&state); draft.lock().unwrap().plan = None;
                        state.set_failed(true); state.set_message(e.into());
                    }
                }
            }) {
                state.set_running(false); state.set_failed(true);
                state.set_message(format!("无法加载缩略图：{e}").into());
            }
        }
    });
    let weak = window.as_weak();
    state.on_submit(move || {
        let Some(win) = weak.upgrade() else { return };
        let state = win.global::<BlankState>();
        if state.get_running() { return; }
        let paths = draft.lock().unwrap();
        let (Some(input), Some(output), Some(plan)) = (paths.source.clone(), paths.destination.clone(), paths.plan.clone()) else { return };
        drop(paths);
        if plan.kept == 0 { return; }
        state.set_message(Default::default());
        state.set_running(true);
        if let Err(e) = jobs::run(win.as_weak(), move || save(&input, &output, &plan), |win, result| {
            let state = win.global::<BlankState>();
            state.set_running(false);
            state.set_failed(result.is_err());
            state.set_message(match result {
                Ok(warning) => {
                    let mut msg = format!("已另存为 {}", state.get_destination());
                    if let Some(warning) = warning { msg.push('\n'); msg.push_str(&warning); }
                    msg.into()
                }
                Err(e) => e.into(),
            });
        }) {
            state.set_running(false); state.set_failed(true);
            state.set_message(format!("无法启动保存：{e}").into());
        }
    });
}

#[cfg(test)]
mod tests;
