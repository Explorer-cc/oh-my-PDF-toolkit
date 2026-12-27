use super::bookmarks::common::{self, execute};
use crate::{
    AppWindow, BookmarkSplitState, ChapterRow,
    pdf::structure::outlines::{self, Chapters, Entry},
};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

struct Draft {
    file: PathBuf,
    items: Vec<Entry>,
}
fn status(win: &AppWindow, busy: bool, msg: String) {
    let s = win.global::<BookmarkSplitState>();
    s.set_busy(busy);
    s.set_message(msg.into());
}

pub(crate) fn bind(win: &AppWindow) {
    let draft = Arc::new(Mutex::new(None));
    let s = win.global::<BookmarkSplitState>();
    s.set_message("可手动勾选，也可自动选择指定层级内的所有书签。".into());
    let weak = win.as_weak();
    let d = draft.clone();
    s.on_choose(move || {
        let Some(win) = weak.upgrade() else { return };
        let Some(file) = rfd::FileDialog::new()
            .add_filter("PDF 文档", &["pdf"])
            .pick_file()
        else {
            return;
        };
        let d = d.clone();
        execute(
            &win,
            status,
            move || {
                let (total, items) = outlines::load(&file)?;
                let rows = items
                    .iter()
                    .enumerate()
                    .map(|(i, e)| {
                        let range = outlines::section(&items, i, total);
                        let span = range.map_or_else(
                            || "没有目标页".to_owned(),
                            |(a, b)| format!("第 {a}–{b} 页"),
                        );
                        ChapterRow {
                            idx: i as i32,
                            label: e.title.as_str().into(),
                            depth: e.level as i32,
                            active: range.is_some(),
                            chosen: false,
                            span: span.into(),
                        }
                    })
                    .collect::<Vec<_>>();
                Ok((Draft { file, items }, rows))
            },
            move |win, (input, rows)| {
                let s = win.global::<BookmarkSplitState>();
                s.set_source(input.file.to_string_lossy().as_ref().into());
                s.set_count(0);
                s.set_message(if rows.is_empty() {
                    "文档没有书签。可先使用“书签管理”添加章节。".into()
                } else {
                    format!("共 {} 个书签。重复文件名自动编号。", rows.len()).into()
                });
                s.set_rows(ModelRc::new(VecModel::from(rows)));
                *d.lock().unwrap() = Some(input);
            },
        );
    });
    let weak = win.as_weak();
    s.on_auto(move |level| {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<BookmarkSplitState>();
        let rows = s.get_rows();
        let mut count = 0;
        for (i, mut r) in rows.iter().enumerate() {
            r.chosen = r.active && r.depth <= level;
            count += i32::from(r.chosen);
            rows.set_row_data(i, r);
        }
        s.set_count(count);
    });
    let weak = win.as_weak();
    s.on_check(move |index, checked| {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<BookmarkSplitState>();
        let rows = s.get_rows();
        if let Some(mut r) = rows.row_data(index as usize)
            && r.active
            && r.chosen != checked
        {
            r.chosen = checked;
            rows.set_row_data(index as usize, r);
            s.set_count(s.get_count() + if checked { 1 } else { -1 });
        }
    });
    let weak = win.as_weak();
    s.on_save(move || {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<BookmarkSplitState>();
        let d = draft.lock().unwrap();
        let Some(input) = d.as_ref() else { return };
        let file = input.file.clone();
        let items = input.items.clone();
        drop(d);
        let plan = Chapters {
            selected: s.get_rows().iter().map(|row| row.chosen).collect(),
            numbered: s.get_numbered(),
            hierarchy: s.get_hierarchy(),
        };
        let Some(folder) = common::folder(&file) else {
            return;
        };
        execute(
            &win,
            status,
            move || outlines::split(&file, &folder, &items, &plan),
            |win, msg| status(win, false, msg),
        );
    });
}
