use std::{
    fmt::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use rfd::FileDialog;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, VecModel};

use crate::{
    AppWindow, WatermarkRow, WatermarkState, jobs,
    pdf::watermark::{Scan, scan},
};

#[derive(Default)]
struct Draft {
    source: Option<PathBuf>,
    scan: Option<Arc<Scan>>,
}

fn clear_message(state: &WatermarkState<'_>) {
    state.set_failed(false);
    state.set_message(Default::default());
}

fn run<T: Send + 'static>(
    window: &AppWindow,
    progress: &'static str,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
    success: impl FnOnce(&AppWindow, T) + Send + 'static,
) {
    let state = window.global::<WatermarkState>();
    clear_message(&state);
    state.set_busy(progress.into());
    if let Err(e) = jobs::run(window.as_weak(), work, move |win, result| {
        let state = win.global::<WatermarkState>();
        state.set_busy(Default::default());
        match result {
            Ok(value) => success(&win, value),
            Err(e) => {
                state.set_failed(true);
                state.set_message(e.into());
            }
        }
    }) {
        state.set_busy(Default::default());
        state.set_failed(true);
        state.set_message(format!("无法启动任务：{e}").into());
    }
}

fn page_summary(pages: &[usize], occurrences: usize) -> String {
    let mut summary = String::from("第 ");
    let mut remaining = pages.iter().copied().peekable();
    while let Some(start) = remaining.next() {
        let mut end = start;
        while remaining.next_if_eq(&(end + 1)).is_some() {
            end += 1;
        }
        let _ = write!(summary, "{start}");
        if end != start {
            let _ = write!(summary, "–{end}");
        }
        if remaining.peek().is_some() {
            summary.push('、');
        }
    }
    let _ = write!(summary, " 页，共 {occurrences} 处");
    summary
}

fn selected(state: &WatermarkState<'_>) -> Vec<usize> {
    state
        .get_rows()
        .iter()
        .enumerate()
        .filter_map(|(i, row)| row.marked.then_some(i))
        .collect()
}

fn selection_changed(state: &WatermarkState<'_>, count: i32) {
    clear_message(state);
    state.set_selected_count(count);
    state.set_cleaned(Image::default());
    state.set_after(false);
    if state.get_original().size().width == 0 {
        state.invoke_preview(state.get_page(), false);
    }
}

fn select_groups(window: &AppWindow, include: impl Fn(&WatermarkRow) -> bool) {
    let state = window.global::<WatermarkState>();
    if !state.get_busy().is_empty() {
        return;
    }
    let rows = state.get_rows();
    let mut count = 0;
    let mut changed = false;
    for (i, mut row) in rows.iter().enumerate() {
        let marked = include(&row);
        count += i32::from(marked);
        if marked != row.marked {
            row.marked = marked;
            rows.set_row_data(i, row);
            changed = true;
        }
    }
    if changed {
        selection_changed(&state, count);
    }
}

pub(super) fn bind(window: &AppWindow) {
    let draft = Arc::new(Mutex::new(Draft::default()));
    let state = window.global::<WatermarkState>();
    state.on_choose_source({
        let draft = draft.clone();
        let weak = window.as_weak();
        move || {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<WatermarkState>();
            if !state.get_busy().is_empty() {
                return;
            }
            let Some(path) = FileDialog::new()
                .add_filter("PDF 文档", &["pdf"])
                .pick_file()
            else {
                return;
            };
            state.set_source(path.to_string_lossy().as_ref().into());
            draft.lock().unwrap().source = Some(path);
            state.invoke_invalidate();
        }
    });
    state.on_invalidate({
        let draft = draft.clone();
        let weak = window.as_weak();
        move || {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<WatermarkState>();
            if !state.get_busy().is_empty() {
                return;
            }
            draft.lock().unwrap().scan = None;
            clear_message(&state);
            state.set_rows(ModelRc::default());
            state.set_selected_count(0);
            state.set_pages(0);
            state.set_page(0);
            state.set_after(false);
            state.set_original(Image::default());
            state.set_cleaned(Image::default());
            state.set_notice(Default::default());
        }
    });
    state.on_scan({
        let draft = draft.clone();
        let weak = window.as_weak();
        move || {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<WatermarkState>();
            if !state.get_busy().is_empty() {
                return;
            }
            let Some(source) = draft.lock().unwrap().source.clone() else {
                return;
            };
            let Some(&depth) = [2, 4, 6].get(state.get_depth_index() as usize) else {
                return;
            };
            let Some(&minimum) = [1, 2, 3, 5].get(state.get_minimum_index() as usize) else {
                return;
            };
            state.invoke_invalidate();
            let draft = draft.clone();
            run(
                &win,
                "正在扫描 PDF 结构…",
                move || {
                    let scan = scan(&source, depth, minimum)?;
                    let rows = scan
                        .groups
                        .iter()
                        .map(|group| WatermarkRow {
                            title: group.title.as_str().into(),
                            reasons: group.reasons.as_str().into(),
                            score: group.score.into(),
                            pages: page_summary(&group.pages, group.occurrences).into(),
                            first: group.pages[0] as i32,
                            marked: group.recommended,
                        })
                        .collect::<Vec<_>>();
                    Ok((scan, rows))
                },
                move |win, (scan, rows)| {
                    let state = win.global::<WatermarkState>();
                    let page = rows
                        .iter()
                        .find(|r| r.marked)
                        .or_else(|| rows.first())
                        .map_or(1, |r| r.first);
                    state.set_selected_count(rows.iter().filter(|r| r.marked).count() as i32);
                    state.set_rows(ModelRc::new(VecModel::from(rows)));
                    state.set_pages(scan.pages as i32);
                    state.set_notice(scan.notice.as_str().into());
                    draft.lock().unwrap().scan = Some(Arc::new(scan));
                    state.invoke_preview(page, false);
                },
            );
        }
    });
    state.on_mark({
        let weak = window.as_weak();
        move |index, marked| {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<WatermarkState>();
            if !state.get_busy().is_empty() {
                return;
            }
            let rows = state.get_rows();
            let Some(mut row) = rows.row_data(index as usize) else {
                return;
            };
            if row.marked == marked {
                return;
            }
            row.marked = marked;
            rows.set_row_data(index as usize, row);
            selection_changed(
                &state,
                state.get_selected_count() + if marked { 1 } else { -1 },
            );
        }
    });
    state.on_select_all({
        let weak = window.as_weak();
        move |all| {
            if let Some(win) = weak.upgrade() {
                select_groups(&win, |_| all);
            }
        }
    });
    state.on_select_high({
        let weak = window.as_weak();
        move || {
            if let Some(win) = weak.upgrade() {
                select_groups(&win, |row| row.score >= 5);
            }
        }
    });
    state.on_preview({
        let draft = draft.clone();
        let weak = window.as_weak();
        move |page, after| {
            let Some(win) = weak.upgrade() else { return };
            let state = win.global::<WatermarkState>();
            if !state.get_busy().is_empty() || !(1..=state.get_pages()).contains(&page) {
                return;
            }
            if after && state.get_selected_count() == 0 {
                return;
            }
            let Some(scan) = draft.lock().unwrap().scan.clone() else {
                return;
            };
            // Cache only this page's pair. Changing a checkmark invalidates just the edited side.
            if page != state.get_page() {
                state.set_original(Image::default());
                state.set_cleaned(Image::default());
                state.set_page(page);
            }
            state.set_after(after);
            clear_message(&state);
            let cached = if after {
                state.get_cleaned()
            } else {
                state.get_original()
            };
            if cached.size().width > 0 {
                return;
            }
            let selection = if after { selected(&state) } else { Vec::new() };
            let progress = if after {
                "正在生成删除后的预览…"
            } else {
                "正在加载原件…"
            };
            run(
                &win,
                progress,
                move || {
                    let rgb = scan.preview(&selection, page as usize)?;
                    Ok(SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                        rgb.as_raw(),
                        rgb.width(),
                        rgb.height(),
                    ))
                },
                move |win, pixels| {
                    let state = win.global::<WatermarkState>();
                    let image = Image::from_rgb8(pixels);
                    if after {
                        state.set_cleaned(image);
                    } else {
                        state.set_original(image);
                    }
                },
            );
        }
    });
    let weak = window.as_weak();
    state.on_save(move || {
        let Some(win) = weak.upgrade() else { return };
        let state = win.global::<WatermarkState>();
        if !state.get_busy().is_empty()
            || !state.get_after()
            || state.get_cleaned().size().width == 0
        {
            return;
        }
        let paths = draft.lock().unwrap();
        let (Some(source), Some(scan)) = (&paths.source, paths.scan.clone()) else {
            return;
        };
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        let mut picker = FileDialog::new()
            .add_filter("PDF 文档", &["pdf"])
            .set_file_name(format!("{stem}_已去水印.pdf"));
        if let Some(dir) = source.parent() {
            picker = picker.set_directory(dir);
        }
        drop(paths);
        let Some(output) = picker.save_file() else {
            return;
        };
        let selection = selected(&state);
        run(
            &win,
            "正在另存为新 PDF…",
            move || scan.save(&selection, &output),
            |win, message| {
                win.global::<WatermarkState>().set_message(message.into());
            },
        );
    });
}
