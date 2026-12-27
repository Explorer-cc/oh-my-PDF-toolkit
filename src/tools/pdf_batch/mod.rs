use std::{
    cell::RefCell,
    fmt::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

use rfd::FileDialog;
use slint::{ComponentHandle, Model, ModelNotify, ModelTracker, SharedString};

use crate::{AppWindow, PdfBatchStatus, jobs, pdf::ghostscript::{self, Operation}};

#[derive(Default)]
pub(super) struct Draft {
    paths: RefCell<Arc<Vec<PathBuf>>>,
    directory: RefCell<Option<PathBuf>>,
    notify: ModelNotify,
}

impl Model for Draft {
    type Data = SharedString;

    fn row_count(&self) -> usize {
        self.paths.borrow().len()
    }

    fn row_data(&self, index: usize) -> Option<Self::Data> {
        let paths = self.paths.borrow();
        let path = paths.get(index)?;
        let name = path.file_name()?.to_string_lossy();
        Some(format!("{name} · {}", path.parent()?.display()).into())
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

pub(super) enum Edit {
    Add,
    Remove(usize),
    Clear,
    ChooseDirectory,
    ResetDirectory,
}

impl Draft {
    pub(super) fn edit(&self, edit: Edit, operation: Operation) -> bool {
        match edit {
            Edit::Add => self.add(operation),
            Edit::Remove(index) => {
                if index >= self.row_count() { return false; }
                Arc::make_mut(&mut self.paths.borrow_mut()).remove(index);
                self.notify.row_removed(index, 1);
                true
            }
            Edit::Clear => {
                Arc::make_mut(&mut self.paths.borrow_mut()).clear();
                self.notify.reset();
                true
            }
            Edit::ChooseDirectory => self.choose_directory(operation),
            Edit::ResetDirectory => {
                self.directory.take();
                true
            }
        }
    }

    pub(super) fn directory(&self) -> SharedString {
        self.directory.borrow().as_ref().map(|path| path.to_string_lossy().as_ref().into()).unwrap_or_default()
    }

    fn add(&self, operation: Operation) -> bool {
        let mut dialog = FileDialog::new().set_title(format!("添加要{}的 PDF", operation.name())).add_filter("PDF 文档", &["pdf"]);
        if let Some(dir) = self.paths.borrow().last().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(paths) = dialog.pick_files() else { return false };
        let start = self.row_count();
        let count = paths.len();
        Arc::make_mut(&mut self.paths.borrow_mut()).extend(paths);
        self.notify.row_added(start, count);
        true
    }

    fn choose_directory(&self, operation: Operation) -> bool {
        let mut dialog = FileDialog::new().set_title(format!("选择{}后 PDF 的保存目录", operation.name()));
        {
            let paths = self.paths.borrow();
            if let Some(dir) = self.directory.borrow().as_deref().or_else(|| paths.first().and_then(|p| p.parent())) {
                dialog = dialog.set_directory(dir);
            }
        }
        let Some(dir) = dialog.pick_folder() else { return false };
        self.directory.replace(Some(dir));
        true
    }

    pub(super) fn start(&self, window: &AppWindow, operation: Operation, dpi: Option<u32>, update: fn(&AppWindow, PdfBatchStatus)) {
        let paths = Arc::clone(&self.paths.borrow());
        let directory = self.directory.borrow().clone();
        update(window, PdfBatchStatus { running: true, ..Default::default() });
        if let Err(error) = jobs::run(
            window.as_weak(),
            move || convert_with_options(operation, &paths, directory.as_deref(), dpi),
            move |window, report| update(&window, status(operation, report)),
        ) {
            update(window, PdfBatchStatus {
                failed: true,
                message: format!("无法启动{}任务。", operation.name()).into(),
                details: error.to_string().into(),
                ..Default::default()
            });
        }
    }
}

#[derive(Default)]
struct Report {
    saved: usize,
    warned: usize,
    failed: usize,
    details: String,
}

#[cfg(test)]
fn convert(operation: Operation, paths: &[PathBuf], directory: Option<&Path>) -> Report {
    convert_with_options(operation,paths,directory,None)
}

fn convert_with_options(operation: Operation, paths: &[PathBuf], directory: Option<&Path>,dpi:Option<u32>) -> Report {
    let mut report = Report::default();
    let mut failures = String::new();
    for source in paths {
        let result = directory.or_else(|| source.parent())
            .ok_or_else(|| "无法确定源文件所在目录，请选择保存目录。".to_owned())
            .and_then(|dir| match (operation,dpi) {
                (Operation::Flatten,Some(dpi))=>super::flatten::rasterize(source,dir,dpi),
                _=>ghostscript::convert(operation, source, dir),
            });
        match result {
            Ok((target, warning)) => {
                report.saved += 1;
                let _ = writeln!(report.details, "已保存：{} → {}", source.display(), target.display());
                if let Some(warning) = warning {
                    report.warned += 1;
                    let _ = writeln!(report.details, "警告：{warning}");
                }
            }
            Err(error) => {
                report.failed += 1;
                let name = source.file_name().unwrap_or(source.as_os_str()).to_string_lossy();
                let _ = writeln!(failures, "失败：{name}：{error}");
            }
        }
    }
    if !failures.is_empty() {
        failures.push_str(&report.details);
        report.details = failures;
    }
    report
}

fn status(operation: Operation, report: Report) -> PdfBatchStatus {
    let mut message = format!("已保存 {} 个 PDF", report.saved);
    if report.warned > 0 {
        let _ = write!(message, "（其中 {} 个有警告）", report.warned);
    }
    if report.failed > 0 {
        let _ = write!(message, "，{} 个{}失败", report.failed, operation.name());
    }
    message.push('。');
    PdfBatchStatus {
        running: false,
        failed: report.failed > 0,
        warned: report.warned > 0,
        message: message.into(),
        details: report.details.trim_end().into(),
    }
}

// Each card owns its model and Slint global, including the completion handler
// used when a job finishes while another card is visible.
macro_rules! bind_pdf_batch {
    ($state:ident, $operation:ident) => {
        pub(crate) fn bind(window: &crate::AppWindow) {
            use super::pdf_batch::{Draft, Edit};
            use crate::{pdf::ghostscript::Operation, $state};
            use slint::ComponentHandle;
            use std::rc::Rc;

            let state = window.global::<$state>();
            let operation = Operation::$operation;
            let draft = Rc::new(Draft::default());
            state.set_files(draft.clone().into());
            let weak = window.as_weak();
            let edit = {
                let weak = weak.clone();
                let draft = draft.clone();
                move |action| {
                    let Some(window) = weak.upgrade() else { return };
                    let state = window.global::<$state>();
                    let directory_changed = matches!(action, Edit::ChooseDirectory | Edit::ResetDirectory);
                    if !state.get_status().running && draft.edit(action, operation) {
                        if directory_changed { state.set_directory(draft.directory()); }
                        state.set_status(Default::default());
                    }
                }
            };
            state.on_add_files({ let edit = edit.clone(); move || edit(Edit::Add) });
            state.on_remove_file({ let edit = edit.clone(); move |i| edit(Edit::Remove(i as usize)) });
            state.on_clear_files({ let edit = edit.clone(); move || edit(Edit::Clear) });
            state.on_choose_directory({ let edit = edit.clone(); move || edit(Edit::ChooseDirectory) });
            state.on_reset_directory(move || edit(Edit::ResetDirectory));
            state.on_start(move || {
                let Some(window) = weak.upgrade() else { return };
                if window.global::<$state>().get_can_start() {
                    let dpi=if matches!(operation,Operation::Flatten) {
                        let settings=window.global::<crate::FlattenState>();
                        settings.get_raster().then_some(settings.get_dpi().clamp(36,600) as u32)
                    }else{None};
                    draft.start(&window, operation, dpi, |window, status| window.global::<$state>().set_status(status));
                }
            });
        }
    };
}

pub(super) use bind_pdf_batch;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn continues_after_a_failure_and_keeps_same_named_outputs_in_both_directory_modes() {
        let first = tempdir().unwrap();
        let second = tempdir().unwrap();
        let common = tempdir().unwrap();
        let files = [first.path().join("样张.pdf"), first.path().join("损坏.pdf"), second.path().join("样张.pdf")];
        for index in [0, 2] {
            fs::write(&files[index], include_bytes!("../page_tools/testdata/labels.pdf")).unwrap();
        }
        fs::write(&files[1], b"not a PDF").unwrap();
        let report = convert(Operation::Outline, &files, None);
        assert_eq!((report.saved, report.failed), (2, 1), "{}", report.details);
        assert!(report.details.contains("损坏.pdf"));
        for dir in [&first, &second] {
            assert!(dir.path().join("样张_转曲.pdf").is_file());
        }

        let existing = common.path().join("样张_扁平化.pdf");
        fs::write(&existing, b"previous output").unwrap();
        let report = convert(Operation::Flatten, &files, Some(common.path()));
        assert_eq!((report.saved, report.failed), (2, 1), "{}", report.details);
        assert_eq!(fs::read(existing).unwrap(), b"previous output");
        for suffix in [2, 3] {
            let name = format!("样张_扁平化 ({suffix}).pdf");
            assert!(report.details.contains(&name));
            assert!(common.path().join(name).is_file());
        }
        assert_eq!(fs::read_dir(common.path()).unwrap().count(), 3);
    }
}
