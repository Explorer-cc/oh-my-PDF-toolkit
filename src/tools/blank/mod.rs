use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use rfd::FileDialog;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer};

use crate::{AppWindow, BlankState, BlankThumb, jobs};

mod detection;
use detection::{Choices, Options, Plan, save, scan_with, thumbnails};

fn clear_preview(state: &BlankState<'_>) {
    state.set_can_save(false);
    state.set_zoomed(Default::default());
    state.set_preview_summary(Default::default());
    state.set_thumbnails(ModelRc::default());
    state.set_sheet(0);
    state.set_sheet_count(0);
    state.set_message(Default::default());
    state.set_failed(false);
}

fn display_sheet(
    state: &BlankState<'_>,
    images: Vec<(i32, image::RgbImage)>,
    sheet: i32,
    size: i32,
    plan: &Plan,
) {
    let tiles = images
        .into_iter()
        .map(|(number, rgb)| {
            let pixels = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
            );
            BlankThumb {
                number,
                checked: plan.selected(number as usize),
                bitmap: Image::from_rgb8(pixels),
            }
        })
        .collect::<Vec<_>>();
    state.set_thumbnails(ModelRc::new(slint::VecModel::from(tiles)));
    state.set_sheet(sheet);
    state.set_page_size(size);
    state.set_sheet_count(plan.candidates.len().div_ceil(size as usize) as i32);
}

fn summary(state: &BlankState<'_>, plan: &Plan) {
    let mut message = format!(
        "共 {} 页，勾选删除 {} 页，保留 {} 页。",
        plan.total,
        plan.removed.len(),
        plan.kept
    );
    if plan.kept == 0 {
        message.push_str("请取消部分勾选，不生成空文件。")
    } else if plan.protected_selections > 0 {
        message.push_str(&format!(
            "文字保护已排除此前勾选的 {} 页。",
            plan.protected_selections
        ));
    } else if !plan.choices_empty() {
        message.push_str("已保留手动选择。")
    }
    state.set_preview_summary(message.into());
    state.set_can_save(plan.kept > 0);
}

#[derive(Default)]
struct Draft {
    choices: Choices,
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
            if state.get_running() {
                return;
            }
            let Some(path) = FileDialog::new()
                .add_filter("PDF 文档", &["pdf"])
                .pick_file()
            else {
                return;
            };
            state.set_source(path.to_string_lossy().as_ref().into());
            clear_preview(&state);
            let mut draft = draft.lock().unwrap();
            draft.choices = Choices::default();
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
            if state.get_running() {
                return;
            }
            let mut picker = FileDialog::new()
                .add_filter("PDF 文档", &["pdf"])
                .set_file_name("去除空白页.pdf");
            let paths = draft.lock().unwrap();
            if let Some(dir) = paths
                .destination
                .as_ref()
                .or(paths.source.as_ref())
                .and_then(|p| p.parent())
            {
                picker = picker.set_directory(dir);
            }
            drop(paths);
            let Some(path) = picker.save_file() else {
                return;
            };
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
            if state.get_running() {
                return;
            }
            let Some(input) = draft.lock().unwrap().source.clone() else {
                return;
            };
            let Ok(threshold) = u8::try_from(state.get_threshold()) else {
                return;
            };
            let Ok(ratio) = state.get_ratio().trim().parse::<f64>() else {
                state.set_failed(true);
                state.set_message("请填写 0 到 100 的白色百分比。".into());
                return;
            };
            if !(0.0..=100.).contains(&ratio)
                || (ratio * 100. - (ratio * 100.).round()).abs() > 1e-8
            {
                state.set_failed(true);
                state.set_message("白色占比为 0 到 100，最多两位小数。".into());
                return;
            }
            let options = Options {
                white: threshold,
                ratio: (ratio * 100.).round() as u32,
                ignore: state.get_ignore() as u32,
                denoise: state.get_denoise(),
                text: state.get_protect(),
            };
            let choices = draft.lock().unwrap().choices.clone();
            let size = state.get_page_size();
            clear_preview(&state);
            draft.lock().unwrap().plan = None;
            state.set_running(true);
            let draft = draft.clone();
            if let Err(e) = jobs::run(
                win.as_weak(),
                move || {
                    let plan = scan_with(&input, options, choices)?;
                    let images = thumbnails(&plan, 0, size as usize)?;
                    Ok::<_, String>((plan, images))
                },
                move |win, result| {
                    let state = win.global::<BlankState>();
                    state.set_running(false);
                    match result {
                        Ok((plan, images)) => {
                            summary(&state, &plan);
                            display_sheet(&state, images, 0, size, &plan);
                            let mut draft = draft.lock().unwrap();
                            draft.choices = plan.choices.clone();
                            draft.plan = Some(Arc::new(plan));
                        }
                        Err(e) => {
                            state.set_failed(true);
                            state.set_message(e.into());
                        }
                    }
                },
            ) {
                state.set_running(false);
                state.set_failed(true);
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
            if state.get_running() || !matches!(size, 8 | 12) || sheet < 0 {
                return;
            }
            let Some(plan) = draft.lock().unwrap().plan.clone() else {
                state.set_page_size(size);
                return;
            };
            let count = plan.candidates.len();
            if count == 0 {
                state.set_page_size(size);
                return;
            }
            if sheet as usize >= count.div_ceil(size as usize) {
                return;
            }
            state.set_running(true);
            state.set_message(Default::default());
            let draft = draft.clone();
            let shown = plan.clone();
            if let Err(e) = jobs::run(
                win.as_weak(),
                move || thumbnails(&plan, sheet as usize, size as usize),
                move |win, result| {
                    let state = win.global::<BlankState>();
                    state.set_running(false);
                    match result {
                        Ok(images) => display_sheet(&state, images, sheet, size, &shown),
                        Err(e) => {
                            clear_preview(&state);
                            draft.lock().unwrap().plan = None;
                            state.set_failed(true);
                            state.set_message(e.into());
                        }
                    }
                },
            ) {
                state.set_running(false);
                state.set_failed(true);
                state.set_message(format!("无法加载缩略图：{e}").into());
            }
        }
    });
    state.on_mark({
        let weak = window.as_weak();
        let draft = draft.clone();
        move |page| {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<BlankState>();
            if state.get_running() {
                return;
            }
            let mut d = draft.lock().unwrap();
            let Some(plan) = d.plan.as_mut() else { return };
            Arc::make_mut(plan).mark(page);
            let plan = plan.clone();
            d.choices = plan.choices.clone();
            drop(d);
            let model = state.get_thumbnails();
            for (i, mut thumb) in model.iter().enumerate() {
                thumb.checked = plan.selected(thumb.number as usize);
                model.set_row_data(i, thumb);
            }
            summary(&state, &plan);
            state.set_message(Default::default());
        }
    });
    state.on_zoom({
        let weak = window.as_weak();
        let draft = draft.clone();
        move |page| {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<BlankState>();
            if state.get_running() {
                return;
            }
            if page <= 0 {
                state.set_zoomed(Default::default());
                return;
            }
            let Some(plan) = draft.lock().unwrap().plan.clone() else {
                return;
            };
            state.set_running(true);
            if let Err(e) = jobs::run(
                win.as_weak(),
                move || plan.zoom(page as usize),
                move |win, result| {
                    let state = win.global::<BlankState>();
                    state.set_running(false);
                    match result {
                        Ok(rgb) => {
                            let pixels = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                                rgb.as_raw(),
                                rgb.width(),
                                rgb.height(),
                            );
                            state.set_zoomed(Image::from_rgb8(pixels));
                            state.set_zoom_number(page);
                        }
                        Err(e) => {
                            state.set_failed(true);
                            state.set_message(e.into())
                        }
                    }
                },
            ) {
                state.set_running(false);
                state.set_failed(true);
                state.set_message(e.to_string().into())
            }
        }
    });
    let weak = window.as_weak();
    state.on_submit(move || {
        let Some(win) = weak.upgrade() else { return };
        let state = win.global::<BlankState>();
        if state.get_running() {
            return;
        }
        let paths = draft.lock().unwrap();
        let (Some(input), Some(output), Some(plan)) = (
            paths.source.clone(),
            paths.destination.clone(),
            paths.plan.clone(),
        ) else {
            return;
        };
        drop(paths);
        if plan.kept == 0 {
            return;
        }
        let numbers = plan
            .removed
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("、");
        state.set_message(Default::default());
        state.set_running(true);
        if let Err(e) = jobs::run(
            win.as_weak(),
            move || save(&input, &output, &plan),
            move |win, result| {
                let state = win.global::<BlankState>();
                state.set_running(false);
                state.set_failed(result.is_err());
                state.set_message(match result {
                    Ok(warning) => {
                        let mut msg = format!(
                            "已另存为 {}。移除的原页码：{}",
                            state.get_destination(),
                            if numbers.is_empty() { "无" } else { &numbers }
                        );
                        if let Some(warning) = warning {
                            msg.push('\n');
                            msg.push_str(&warning);
                        }
                        msg.into()
                    }
                    Err(e) => e.into(),
                });
            },
        ) {
            state.set_running(false);
            state.set_failed(true);
            state.set_message(format!("无法启动保存：{e}").into());
        }
    });
}

#[cfg(test)]
mod tests;
