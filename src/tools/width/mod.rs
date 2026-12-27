use std::rc::Rc;

use slint::ComponentHandle;

use super::page_tools::Paths;
use crate::{
    AppWindow, WidthPreview, WidthState, jobs,
    pdf::width::{self, Target, Widths},
};

fn target(mode: i32, mm: &str, height: &str, orientation: i32) -> Result<Target, String> {
    match mode {
        0 => Ok(Target::Widest),
        1 => Ok(Target::Narrowest),
        3 => height
            .trim()
            .parse()
            .map(Target::Height)
            .map_err(|_| "请输入页高（毫米）。".into()),
        4..=6 => {
            let (width, height) = match mode {
                4 => (210., 297.),
                5 => (297., 420.),
                _ => (
                    mm.trim().parse().map_err(|_| "请输入页宽")?,
                    height.trim().parse().map_err(|_| "请输入页高")?,
                ),
            };
            Ok(Target::Paper {
                width,
                height,
                orientation,
            })
        }
        _ => mm
            .trim()
            .parse()
            .map(Target::Millimeters)
            .map_err(|_| "请输入目标页宽，单位为毫米。".into()),
    }
}

fn preview(widths: &Widths, mode: i32, mm: &str, height: &str, orientation: i32) -> WidthPreview {
    match target(mode, mm, height, orientation).and_then(|mode| widths.target(mode)) {
        Ok(_) if mode >= 4 => WidthPreview {
            valid: true,
            target: "固定纸张".into(),
            changes: "等比缩放并居中，空余区域留白。".into(),
        },
        Ok(points) if mode == 3 => WidthPreview {
            valid: true,
            target: width::mm(points).into(),
            changes: "按指定高度等比缩放每页。".into(),
        },
        Ok(points) => WidthPreview {
            valid: true,
            target: width::mm(points).into(),
            changes: widths.changes(points).into(),
        },
        Err(error) => WidthPreview {
            valid: false,
            target: Default::default(),
            changes: error.into(),
        },
    }
}

fn finish(window: &AppWindow, result: Result<String, String>) {
    let state = window.global::<WidthState>();
    state.set_running(false);
    state.set_failed(result.is_err());
    state.set_message(result.unwrap_or_else(|e| e).into());
}

pub(super) fn bind(window: &AppWindow) {
    let state = window.global::<WidthState>();
    let paths = Rc::new(Paths::default());
    state.on_pick_source({
        let ui = window.as_weak();
        let paths = paths.clone();
        move || {
            let Some(win) = ui.upgrade() else { return };
            let state = win.global::<WidthState>();
            if state.get_running() {
                return;
            }
            let Some(path) = paths.source() else { return };
            state.set_source(path.to_string_lossy().as_ref().into());
            state.set_details(Default::default());
            state.set_running(true);
            state.set_failed(false);
            state.set_message("正在读取各页宽度…".into());
            let task = jobs::run(
                win.as_weak(),
                move || width::inspect(&path),
                |win, result| {
                    let state = win.global::<WidthState>();
                    match result {
                        Ok(widths) => {
                            let range = if widths.uniform() {
                                format!("页宽 {}", width::mm(widths.widest))
                            } else {
                                format!(
                                    "最窄 {}，最宽 {}",
                                    width::mm(widths.narrowest),
                                    width::mm(widths.widest)
                                )
                            };
                            let details = format!("共 {} 页，{range}", widths.len());
                            state.on_preview(move |mode, mm, h, o| {
                                preview(&widths, mode, mm.as_str(), h.as_str(), o)
                            });
                            state.set_details(details.into());
                            state.set_running(false);
                            state.set_message(Default::default());
                        }
                        Err(error) => finish(&win, Err(error)),
                    }
                },
            );
            if let Err(e) = task {
                finish(&win, Err(format!("无法启动读取任务：{e}")));
            }
        }
    });
    state.on_pick_output({
        let ui = window.as_weak();
        let paths = paths.clone();
        move || {
            let Some(win) = ui.upgrade() else { return };
            let state = win.global::<WidthState>();
            if state.get_running() {
                return;
            }
            let Some(path) = paths.output(false, "统一页面尺寸.pdf") else {
                return;
            };
            state.set_output(path.to_string_lossy().as_ref().into());
            if !state.get_details().is_empty() {
                state.set_message(Default::default());
            }
        }
    });
    let ui = window.as_weak();
    state.on_submit(move || {
        let Some(win) = ui.upgrade() else { return };
        let state = win.global::<WidthState>();
        if state.get_running() || state.get_details().is_empty() {
            return;
        }
        let Some((source, output)) = paths.snapshot() else {
            return;
        };
        let mode = match target(
            state.get_mode(),
            state.get_millimeters().as_str(),
            state.get_height_mm().as_str(),
            state.get_orientation(),
        ) {
            Ok(mode) => mode,
            Err(e) => return finish(&win, Err(e)),
        };
        state.set_running(true);
        state.set_failed(false);
        state.set_message("正在调整尺寸并保存…".into());
        let task = jobs::run(
            win.as_weak(),
            move || width::execute(&source, &output, mode),
            |win, result| finish(&win, result),
        );
        if let Err(e) = task {
            finish(&win, Err(format!("无法启动保存任务：{e}")));
        }
    });
}
