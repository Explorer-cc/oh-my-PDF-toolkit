pub(super) mod common;

use crate::{
    AppWindow, BookmarkRow, BookmarksState,
    pdf::structure::{
        self,
        outlines::{self, Entry, subtree_end},
    },
};
use common::execute;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
};

type History = VecDeque<Vec<Entry>>;
#[derive(Default)]
struct Draft {
    input: PathBuf,
    items: Vec<Entry>,
    undo: History,
    redo: History,
    pending: Vec<PathBuf>,
}

impl Draft {
    fn history(&mut self, items: Vec<Entry>) {
        self.redo.clear();
        if self.undo.len() >= 60 {
            self.undo.pop_front();
        }
        self.undo
            .push_back(std::mem::replace(&mut self.items, items));
    }

    fn render(&self, s: &BookmarksState<'_>, selected: usize) {
        let search = s.get_query().to_lowercase();
        let rows = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, e)| e.title.to_lowercase().contains(&search))
            .map(|(i, e)| BookmarkRow {
                idx: i as i32,
                marked: false,
                label: e.title.as_str().into(),
                depth: e.level as i32,
                page: e.page as i32,
                ink: slint::Color::from_rgb_u8(e.rgb[0], e.rgb[1], e.rgb[2]),
            })
            .collect::<Vec<_>>();
        let visible = rows.iter().any(|row| row.idx as usize == selected);
        s.set_rows(ModelRc::new(VecModel::from(rows)));
        s.set_has_marked(false);
        s.set_total(self.items.len() as i32);
        s.set_can_undo(!self.undo.is_empty());
        s.set_can_redo(!self.redo.is_empty());
        self.focus(s, visible.then_some(selected));
        if !visible && !self.items.is_empty() {
            s.set_page(0);
            s.set_bitmap(Default::default());
            s.set_message("请从列表中选择书签。".into());
        }
    }

    // Resolve both the confirmation and the edit against the visible rows.
    // A marked parent already includes any marked descendants.
    fn deletion_ranges(
        &self,
        s: &BookmarksState<'_>,
    ) -> Result<Vec<std::ops::Range<usize>>, String> {
        let rows = s.get_rows();
        let marked = rows.iter().any(|row| row.marked);
        let mut ranges = Vec::new();
        let mut end = 0;
        for row in rows.iter() {
            let start = row.idx as usize;
            let chosen = if marked {
                row.marked
            } else {
                row.idx == s.get_selected()
            };
            if chosen && start >= end && start < self.items.len() {
                end = subtree_end(&self.items, start);
                ranges.push(start..end);
            }
        }
        if ranges.is_empty() {
            return Err("请先选择要删除的书签。".into());
        }
        Ok(ranges)
    }

    fn focus(&self, s: &BookmarksState<'_>, index: Option<usize>) {
        s.set_confirm(0);
        if let Some(index) = index
            && let Some(e) = self.items.get(index)
        {
            s.set_selected(index as i32);
            s.set_name(e.title.as_str().into());
            s.set_color_text(outlines::color(e.rgb).into());
            s.set_page(e.page as i32);
        } else {
            s.set_selected(-1);
            s.set_name(Default::default());
            s.set_color_text("#000000".into());
        }
    }

    fn edit(&mut self, s: &BookmarksState<'_>, action: &str) -> Result<usize, String> {
        let i = s.get_selected() as usize;
        if matches!(action, "undo" | "redo") {
            let (from, to) = if action == "undo" {
                (&mut self.undo, &mut self.redo)
            } else {
                (&mut self.redo, &mut self.undo)
            };
            let old = from.pop_back().ok_or("没有更多可恢复的操作。")?;
            to.push_back(std::mem::replace(&mut self.items, old));
            return Ok(i.min(self.items.len().saturating_sub(1)));
        }
        let mut entries = self.items.clone();
        if i >= entries.len() && !matches!(action, "add" | "clear" | "delete") {
            return Err("请先选择书签。".into());
        }
        let mut index = i;
        match action {
            "clear" => entries.clear(),
            "delete" => {
                let ranges = self.deletion_ranges(s)?;
                let first = ranges[0].start;
                for range in ranges.into_iter().rev() {
                    entries.drain(range);
                }
                index = first.min(entries.len().saturating_sub(1));
            }
            "edit" | "add" => {
                let mut entry = if action == "edit" {
                    entries[i].clone()
                } else {
                    Entry {
                        level: entries.get(i).map_or(1, |e| e.level),
                        open: true,
                        ..Default::default()
                    }
                };
                let page = s.get_page() as usize;
                if page != entry.page {
                    entry.view.clear();
                    entry.uri = None;
                    entry.page = page;
                }
                entry.title = s.get_name().trim().to_string();
                entry.rgb = outlines::parse_color(s.get_color_text().as_str())?;
                if action == "edit" {
                    entries[i] = entry;
                } else {
                    index = if i < entries.len() {
                        subtree_end(&entries, i)
                    } else {
                        entries.len()
                    };
                    entries.insert(index, entry);
                }
            }
            "up" | "down" => {
                let level = entries[i].level;
                let after = subtree_end(&entries, i);
                if action == "up" {
                    let prev = (0..i)
                        .rev()
                        .find(|j| entries[*j].level <= level)
                        .filter(|j| entries[*j].level == level)
                        .ok_or("已是同级第一项。")?;
                    entries[prev..after].rotate_left(i - prev);
                    index = prev;
                } else {
                    if entries.get(after).is_none_or(|e| e.level != level) {
                        return Err("已是同级最后一项。".into());
                    }
                    let end = subtree_end(&entries, after);
                    entries[i..end].rotate_left(after - i);
                    index = i + end - after;
                }
            }
            "indent" | "outdent" => {
                index = relocate(&mut entries, i, i, if action == "indent" { 1 } else { -1 })?;
            }
            _ => return Err("未知操作。".into()),
        }
        outlines::validate(&entries, s.get_pages() as usize)?;
        self.history(entries);
        Ok(index)
    }
}

fn relocate(items: &mut Vec<Entry>, from: usize, to: usize, dx: i32) -> Result<usize, String> {
    if from >= items.len() || to >= items.len() {
        return Err("目标位置无效。".into());
    }
    let end = subtree_end(items, from);
    if to > from && to < end {
        return Err("不能移动到自身的子目录。".into());
    }
    let old = items[from].level;
    let base = items[to].level;
    let new = if dx > 0 {
        base + 1
    } else if dx < 0 {
        base.checked_sub(1)
            .filter(|l| *l > 0)
            .ok_or("已是一级书签。")?
    } else {
        base
    };
    let mut at = if to > from {
        subtree_end(items, to)
    } else {
        to
    };
    // Promote a subtree after its old parent's remaining children.
    if to == from
        && dx < 0
        && let Some(parent) = (0..from).rev().find(|i| items[*i].level < old)
    {
        at = subtree_end(items, parent);
    }
    if dx > 0 && to != from {
        at = subtree_end(items, to);
    }
    if dx > 0 && to == from && (from == 0 || items[from - 1].level < old) {
        return Err("需要前一个同级书签作为父项。".into());
    }
    if at >= end {
        at -= end - from;
    }
    let mut subtree = items.drain(from..end).collect::<Vec<_>>();
    if at == 0 && new > 1 || at > 0 && new > items[at - 1].level + 1 {
        return Err("该位置无法放入所选层级。".into());
    }
    for e in &mut subtree {
        e.level = e.level - old + new;
    }
    items.splice(at..at, subtree);
    Ok(at)
}

fn status(win: &AppWindow, busy: bool, msg: String) {
    let s = win.global::<BookmarksState>();
    s.set_busy(busy);
    s.set_message(msg.into());
}
fn show(win: &AppWindow, input: PathBuf) {
    let page = win.global::<BookmarksState>().get_page() as usize;
    win.global::<BookmarksState>()
        .set_bitmap(Default::default());
    if page == 0 {
        win.global::<BookmarksState>()
            .set_message("页码 0 表示没有文档内跳转。更改页码会替换原链接。".into());
        return;
    }
    execute(
        win,
        status,
        move || structure::preview(&input, page),
        |win, image| {
            let s = win.global::<BookmarksState>();
            s.set_bitmap(common::image(image));
            s.set_message(
                "拖动可排序，横向拖动调整层级。TXT 每行写标题和页码，以缩进分级。".into(),
            );
        },
    );
}

type Shared = Arc<Mutex<Draft>>;
fn action(win: &AppWindow, d: &Shared, command: &str) -> Result<(), String> {
    let s = win.global::<BookmarksState>();
    if s.get_busy() {
        return Ok(());
    }
    let confirm = s.get_confirm();
    s.set_confirm(0);
    match command {
        "open" => {
            let Some(file) = rfd::FileDialog::new()
                .add_filter("PDF 文档", &["pdf"])
                .pick_file()
            else {
                return Ok(());
            };
            let d = d.clone();
            execute(
                win,
                status,
                move || outlines::load(&file).map(|data| (file, data)),
                move |win, (file, (pages, items))| {
                    let s = win.global::<BookmarksState>();
                    s.set_source(file.to_string_lossy().as_ref().into());
                    s.set_query(Default::default());
                    s.set_pages(pages as i32);
                    s.set_page(1);
                    let state = Draft {
                        input: file.clone(),
                        items,
                        ..Default::default()
                    };
                    state.render(&s, 0);
                    *d.lock().unwrap() = state;
                    show(win, file);
                },
            );
        }
        "save" => {
            let (input, items) = {
                let a = d.lock().unwrap();
                (a.input.clone(), a.items.clone())
            };
            let Some(path) = common::filename(&input, "书签") else {
                return Ok(());
            };
            execute(
                win,
                status,
                move || outlines::save(&input, &path, &items).map(|_| path),
                |win, path| {
                    status(win, false, format!("已保存 {}", path.display()));
                },
            );
        }
        "export" => {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("JSON", &["json"])
                .set_file_name("书签.json")
                .save_file()
            else {
                return Ok(());
            };
            let items = d.lock().unwrap().items.clone();
            execute(
                win,
                status,
                move || outlines::export(&path, &items).map(|_| path),
                |win, path| status(win, false, format!("已导出 {}", path.display())),
            );
        }
        "import" => {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("书签文件", &["json", "txt"])
                .pick_file()
            else {
                return Ok(());
            };
            let pages = s.get_pages() as usize;
            let d = d.clone();
            execute(
                win,
                status,
                move || outlines::read_import(&path, pages),
                move |win, items| {
                    let s = win.global::<BookmarksState>();
                    let mut state = d.lock().unwrap();
                    state.history(items);
                    s.set_query(Default::default());
                    state.render(&s, 0);
                    show(win, state.input.clone());
                },
            );
        }
        "filter" => d.lock().unwrap().render(&s, s.get_selected() as usize),
        "prev" | "next" | "preview" => {
            if command != "preview" {
                s.set_page(s.get_page() + if command == "prev" { -1 } else { 1 });
            }
            show(win, d.lock().unwrap().input.clone());
        }
        "delete" => {
            let draft = d.lock().unwrap();
            let ranges = draft.deletion_ranges(&s)?;
            let count: usize = ranges.iter().map(|r| r.len()).sum();
            let first = &draft.items[ranges[0].start].title;
            let title = if ranges.len() == 1 {
                format!("「{first}」")
            } else {
                format!("「{first}」等 {} 个分支", ranges.len())
            };
            s.set_delete_prompt(format!("共 {count} 项，删除{title}及其子项？").into());
            s.set_confirm(1);
        }
        "clear" => s.set_confirm(2),
        "batch" => {
            let Some(paths) = common::select_pdfs() else {
                return Ok(());
            };
            let desc = format!("已选 {} 份，确认后选择另存目录。", paths.len());
            d.lock().unwrap().pending = paths;
            s.set_message(desc.into());
            s.set_confirm(3);
        }
        "confirm" if confirm == 3 => {
            let inputs = std::mem::take(&mut d.lock().unwrap().pending);
            let Some(folder) = common::folder(inputs.first().ok_or("请选择文件。")?) else {
                return Ok(());
            };
            execute(
                win,
                status,
                move || {
                    Ok(structure::batch(
                        &inputs,
                        &folder,
                        "无书签",
                        |src, out| outlines::save(src, out, &[]).map(|_| String::new()),
                    ))
                },
                |win, msg| status(win, false, msg),
            );
        }
        _ => {
            let cmd = if command == "confirm" {
                match confirm {
                    1 => "delete",
                    2 => "clear",
                    _ => return Ok(()),
                }
            } else {
                command
            };
            let mut state = d.lock().unwrap();
            let index = state.edit(&s, cmd)?;
            s.set_query(Default::default());
            state.render(&s, index);
            show(win, state.input.clone());
        }
    }
    Ok(())
}

pub(crate) fn bind(win: &AppWindow) {
    let d = Shared::default();
    let s = win.global::<BookmarksState>();
    s.set_message("支持树形编辑、JSON 导入导出与 TXT 批量导入。没有目标页的书签显示为 —。".into());
    let weak = win.as_weak();
    let draft = d.clone();
    s.on_mark(move |idx, marked| {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<BookmarksState>();
        let rows = s.get_rows();
        if let Some(mut row) = rows.row_data(idx as usize) {
            row.marked = marked;
            rows.set_row_data(idx as usize, row);
            s.set_has_marked(rows.iter().any(|r| r.marked));
            s.set_confirm(0);
        }
    });
    let weak = win.as_weak();
    s.on_select(move |i| {
        let Some(win) = weak.upgrade() else { return };
        let state = draft.lock().unwrap();
        let s = win.global::<BookmarksState>();
        state.focus(&s, Some(i as usize));
        show(&win, state.input.clone());
    });
    let weak = win.as_weak();
    let draft = d.clone();
    s.on_move_item(move |from, to, dx| {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<BookmarksState>();
        let rows = s.get_rows();
        let Some(a) = rows.row_data(from as usize) else {
            return;
        };
        let Some(b) = rows.row_data(to.clamp(0, rows.row_count() as i32 - 1) as usize) else {
            return;
        };
        let mut state = draft.lock().unwrap();
        let mut entries = state.items.clone();
        match relocate(&mut entries, a.idx as usize, b.idx as usize, dx)
            .and_then(|idx| outlines::validate(&entries, s.get_pages() as usize).map(|_| idx))
        {
            Ok(i) => {
                state.history(entries);
                state.render(&s, i);
                show(&win, state.input.clone());
            }
            Err(e) => status(&win, false, e),
        }
    });
    let weak = win.as_weak();
    s.on_action(move |cmd| {
        let Some(win) = weak.upgrade() else { return };
        if let Err(e) = action(&win, &d, cmd.as_str()) {
            status(&win, false, e);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Vec<Entry> {
        [("A", 1), ("B", 2), ("C", 2), ("D", 1)]
            .into_iter()
            .map(|(name, level)| Entry {
                level,
                title: name.into(),
                page: 1,
                ..Entry::default()
            })
            .collect()
    }
    #[test]
    fn drag_updates_subtrees_and_moves_entire_branches() {
        let mut entries = sample();
        let idx = relocate(&mut entries, 0, 3, 0).unwrap();
        assert_eq!(idx, 1);
        assert_eq!(
            entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
            ["D", "A", "B", "C"]
        );
        relocate(&mut entries, idx, idx, 1).unwrap();
        assert_eq!(
            entries.iter().map(|e| e.level).collect::<Vec<_>>(),
            [1, 2, 3, 3]
        );
        relocate(&mut entries, 2, 2, -1).unwrap();
        assert_eq!(
            entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
            ["D", "A", "C", "B"]
        );
        assert_eq!(
            entries.iter().map(|e| e.level).collect::<Vec<_>>(),
            [1, 2, 3, 2]
        );
        assert!(relocate(&mut entries, 1, 2, 0).is_err());
    }
}
