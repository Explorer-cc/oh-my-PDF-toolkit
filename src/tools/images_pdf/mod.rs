mod export;

use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc};

use rfd::FileDialog;
use slint::{ComponentHandle, Model, ModelNotify, ModelTracker, Weak};

use crate::{AppWindow, ImagesPdfRow, ImagesPdfState, jobs};

#[derive(Default)]
struct Images {
    paths: RefCell<Arc<Vec<PathBuf>>>,
    notify: ModelNotify,
}

impl Model for Images {
    type Data = ImagesPdfRow;

    fn row_count(&self) -> usize {
        self.paths.borrow().len()
    }

    fn row_data(&self, index: usize) -> Option<Self::Data> {
        let paths = self.paths.borrow();
        let path = paths.get(index)?;
        let name = path.file_name().unwrap_or_else(|| path.as_os_str());
        Some(ImagesPdfRow {
            name: name.to_string_lossy().as_ref().into(),
            path: path.to_string_lossy().as_ref().into(),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

impl Images {
    fn append(&self, paths: Vec<PathBuf>) {
        let start = self.row_count();
        let count = paths.len();
        Arc::make_mut(&mut self.paths.borrow_mut()).extend(paths);
        self.notify.row_added(start, count);
    }

    fn move_file(&self, from: usize, to: usize) {
        if from.max(to) < self.row_count() && from.abs_diff(to) == 1 {
            Arc::make_mut(&mut self.paths.borrow_mut()).swap(from, to);
            self.notify.row_changed(from);
            self.notify.row_changed(to);
        }
    }

    fn reorder(&self, apply: fn(&mut [PathBuf])) -> bool {
        if self.row_count() < 2 { return false; }
        apply(Arc::make_mut(&mut self.paths.borrow_mut()).as_mut_slice());
        self.notify.reset();
        true
    }

    fn remove(&self, index: usize) {
        if index < self.row_count() {
            Arc::make_mut(&mut self.paths.borrow_mut()).remove(index);
            self.notify.row_removed(index, 1);
        }
    }
}

struct Draft {
    window: Weak<AppWindow>,
    images: Rc<Images>,
    destination: RefCell<Option<PathBuf>>,
}

impl Draft {
    fn edit(&self, change: impl FnOnce() -> bool) {
        let Some(window) = self.window.upgrade() else { return };
        let state = window.global::<ImagesPdfState>();
        if !state.get_running() && change() {
            state.set_saved(false);
            state.set_error(Default::default());
        }
    }

    fn add(&self) {
        self.edit(|| {
            let mut dialog = FileDialog::new().set_title("添加图片").add_filter("图片", &["png", "jpg", "jpeg"]);
            if let Some(dir) = self.images.paths.borrow().last().and_then(|p| p.parent()) {
                dialog = dialog.set_directory(dir);
            }
            let Some(paths) = dialog.pick_files() else { return false };
            self.images.append(paths);
            true
        });
    }

    fn save(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let state = window.global::<ImagesPdfState>();
        if state.get_running() || self.images.row_count() == 0 { return; }
        // The native chooser confirms overwrites on every export, including a repeated export.
        let mut dialog = FileDialog::new().set_title("将图片保存为 PDF").add_filter("PDF 文档", &["pdf"])
            .set_file_name("图片合并.pdf");
        if let Some(path) = self.destination.borrow().as_deref() {
            if let Some(dir) = path.parent() { dialog = dialog.set_directory(dir); }
            if let Some(name) = path.file_name().and_then(|s| s.to_str()) { dialog = dialog.set_file_name(name); }
        } else if let Some(dir) = self.images.paths.borrow().first().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else { return };
        state.set_output_path(path.to_string_lossy().as_ref().into());
        self.destination.replace(Some(path.clone()));
        state.set_error(Default::default());
        state.set_saved(false);
        state.set_running(true);
        let paths = Arc::clone(&self.images.paths.borrow());
        if let Err(e) = jobs::run(window.as_weak(), move || export::save(&paths, &path), finish) {
            finish(window, Err(format!("无法启动导出任务：{e}")));
        }
    }
}

fn finish(window: AppWindow, result: Result<(), String>) {
    let state = window.global::<ImagesPdfState>();
    state.set_running(false);
    match result {
        Ok(()) => state.set_saved(true),
        Err(e) => state.set_error(e.into()),
    }
}

pub(crate) fn bind(window: &AppWindow) {
    let state = window.global::<ImagesPdfState>();
    let draft = Rc::new(Draft {
        window: window.as_weak(),
        images: Rc::default(),
        destination: RefCell::default(),
    });
    state.set_files(draft.images.clone().into());
    state.on_add_images({ let d = draft.clone(); move || d.add() });
    state.on_move_image({
        let d = draft.clone();
        move |from, to| d.edit(|| { d.images.move_file(from as usize, to as usize); true })
    });
    state.on_reverse_files({
        let d = draft.clone();
        move || d.edit(|| d.images.reorder(<[PathBuf]>::reverse))
    });
    state.on_sort_files({
        let d = draft.clone();
        move || d.edit(|| d.images.reorder(|paths| paths.sort_by(|a, b| super::compare_file_names(a, b))))
    });
    state.on_remove_image({
        let d = draft.clone();
        move |index| d.edit(|| { d.images.remove(index as usize); true })
    });
    state.on_export_pdf(move || draft.save());
}

#[cfg(test)]
mod tests;
