use std::{cell::RefCell, path::PathBuf, rc::Rc};

use rfd::FileDialog;
use slint::{ComponentHandle, Model, ModelNotify, ModelTracker, SharedString, Weak};

use crate::{
    AppWindow, MergeRow, MergeState, jobs,
    pdf::{self, MergeInput},
};

#[derive(Clone)]
struct Row {
    path: PathBuf,
    pages: String,
    reversed: bool,
}

struct Draft {
    window: Weak<AppWindow>,
    inputs: RefCell<Vec<Row>>,
    output: RefCell<Option<PathBuf>>,
    notify: ModelNotify,
}

// Project native paths for display only; no filesystem operation uses these strings.
impl Model for Draft {
    type Data = MergeRow;

    fn row_count(&self) -> usize {
        self.inputs.borrow().len()
    }

    fn row_data(&self, index: usize) -> Option<MergeRow> {
        let inputs = self.inputs.borrow();
        let item = inputs.get(index)?;
        let name = item
            .path
            .file_name()
            .unwrap_or_else(|| item.path.as_os_str());
        Some(MergeRow {
            name: name.to_string_lossy().as_ref().into(),
            path: item.path.to_string_lossy().as_ref().into(),
            pages: item.pages.as_str().into(),
            reversed: item.reversed,
            picture: pdf::page_edit::is_picture(&item.path),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

fn sort_by_file_name(inputs: &mut [Row]) {
    inputs.sort_by(|a, b| super::compare_file_names(&a.path, &b.path));
}

impl Draft {
    fn edit(&self, action: impl FnOnce(&MergeState<'_>) -> bool) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<MergeState>();
        if !state.get_running() && action(&state) {
            clear_result(&state);
        }
    }

    fn add(&self) {
        self.edit(|_| {
            let Some(paths) = FileDialog::new()
                .add_filter("PDF 或图片", &["pdf", "jpg", "jpeg", "png"])
                .set_title("添加 PDF 或图片")
                .pick_files()
            else {
                return false;
            };
            let start = self.row_count();
            let count = paths.len();
            self.inputs
                .borrow_mut()
                .extend(paths.into_iter().map(|path| Row {
                    reversed: false,
                    path,
                    pages: String::new(),
                }));
            self.notify.row_added(start, count);
            true
        });
    }

    fn move_row(&self, from: i32, to: i32) {
        self.edit(|_| {
            let (from, to) = (from as usize, to as usize);
            let count = self.row_count();
            if from >= count || to >= count || from == to {
                return false;
            }
            let mut rows = self.inputs.borrow_mut();
            let item = rows.remove(from);
            rows.insert(to, item);
            drop(rows);
            self.notify.reset();
            true
        });
    }

    fn reorder(&self, apply: fn(&mut [Row])) {
        self.edit(|_| {
            if self.row_count() < 2 {
                return false;
            }
            apply(&mut self.inputs.borrow_mut());
            self.notify.reset();
            true
        });
    }

    fn remove(&self, index: i32) {
        self.edit(|_| {
            let index = index as usize;
            if index >= self.row_count() {
                return false;
            }
            self.inputs.borrow_mut().remove(index);
            self.notify.row_removed(index, 1);
            true
        });
    }

    fn set_pages(&self, index: i32, pages: SharedString) {
        self.edit(|_| {
            let index = index as usize;
            let mut inputs = self.inputs.borrow_mut();
            let Some(item) = inputs.get_mut(index) else {
                return false;
            };
            if item.pages == pages.as_str() {
                return false;
            }
            item.pages.clear();
            item.pages.push_str(pages.as_str());
            drop(inputs);
            self.notify.row_changed(index);
            true
        });
    }

    fn choose_output(&self) {
        self.edit(|state| {
            let mut dialog = pdf_dialog()
                .set_title("保存合并后的 PDF")
                .set_file_name("合并结果.pdf");
            if let Some(output) = self.output.borrow().as_deref() {
                if let Some(dir) = output.parent() {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(name) = output.file_name().and_then(|s| s.to_str()) {
                    dialog = dialog.set_file_name(name);
                }
            } else if let Some(dir) = self.inputs.borrow().first().and_then(|i| i.path.parent()) {
                dialog = dialog.set_directory(dir);
            }
            let Some(path) = dialog.save_file() else {
                return false;
            };
            state.set_output_path(path.to_string_lossy().as_ref().into());
            self.output.replace(Some(path));
            true
        });
    }

    fn submit(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = window.global::<MergeState>();
        if state.get_running() || self.row_count() == 0 {
            return;
        }
        let Some(output) = self.output.borrow().clone() else {
            return;
        };
        let (inputs, reverse): (Vec<_>, Vec<_>) = self
            .inputs
            .borrow()
            .iter()
            .map(|r| {
                (
                    MergeInput {
                        path: r.path.clone(),
                        pages: r.pages.clone(),
                    },
                    r.reversed,
                )
            })
            .unzip();
        let collate = state.get_collate();

        clear_result(&state);
        state.set_running(true);
        if let Err(err) = jobs::run(
            window.as_weak(),
            move || pdf::page_edit::mix(&inputs, &output, &reverse, collate),
            finish,
        ) {
            state.set_running(false);
            state.set_error(format!("无法启动合并任务：{err}").into());
        }
    }
}

fn pdf_dialog() -> FileDialog {
    FileDialog::new().add_filter("PDF 文档", &["pdf"])
}

fn clear_result(state: &MergeState<'_>) {
    state.set_saved(false);
    state.set_saved_path(SharedString::default());
    state.set_warning(SharedString::default());
    state.set_error(SharedString::default());
}

fn finish(window: AppWindow, result: Result<(PathBuf, Option<String>), String>) {
    let state = window.global::<MergeState>();
    state.set_running(false);
    match result {
        Ok((path, warning)) => {
            state.set_saved_path(path.to_string_lossy().as_ref().into());
            state.set_saved(true);
            if let Some(message) = warning {
                state.set_warning(message.into());
            }
        }
        Err(error) => state.set_error(error.into()),
    }
}

pub(crate) fn bind(window: &AppWindow) {
    let state = window.global::<MergeState>();
    let draft = Rc::new(Draft {
        window: window.as_weak(),
        inputs: RefCell::default(),
        output: RefCell::default(),
        notify: ModelNotify::default(),
    });
    state.set_files(draft.clone().into());
    state.on_add_files({
        let draft = draft.clone();
        move || draft.add()
    });
    state.on_move_file({
        let draft = draft.clone();
        move |from, to| draft.move_row(from, to)
    });
    state.on_toggle_reverse({
        let d = draft.clone();
        move |i| {
            d.edit(|_| {
                let i = i as usize;
                let mut inputs = d.inputs.borrow_mut();
                let Some(row) = inputs.get_mut(i) else {
                    return false;
                };
                row.reversed = !row.reversed;
                drop(inputs);
                d.notify.row_changed(i);
                true
            })
        }
    });
    state.on_toggle_collate({
        let d = draft.clone();
        move || {
            d.edit(|s| {
                s.set_collate(!s.get_collate());
                true
            })
        }
    });
    state.on_reverse_files({
        let draft = draft.clone();
        move || draft.reorder(<[Row]>::reverse)
    });
    state.on_sort_files({
        let draft = draft.clone();
        move || draft.reorder(sort_by_file_name)
    });
    state.on_remove_file({
        let draft = draft.clone();
        move |index| draft.remove(index)
    });
    state.on_edit_pages({
        let draft = draft.clone();
        move |index, pages| draft.set_pages(index, pages)
    });
    state.on_choose_output({
        let draft = draft.clone();
        move || draft.choose_output()
    });
    state.on_submit(move || draft.submit());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_names_keep_their_page_ranges_and_ignore_parent_directories() {
        let mut inputs: Vec<_> = [11, 1, 10, 9, 2, 8, 3, 7, 4, 6, 5]
            .into_iter()
            .map(|n| Row {
                reversed: false,
                path: PathBuf::from(format!("{}/{n}.pdf", 12 - n)),
                pages: n.to_string(),
            })
            .collect();
        sort_by_file_name(&mut inputs);
        for (row, n) in inputs.iter().zip(1..=11) {
            assert_eq!(
                row.path.file_name().unwrap().to_str().unwrap(),
                format!("{n}.pdf")
            );
            assert_eq!(row.pages, n.to_string());
        }
    }
}
