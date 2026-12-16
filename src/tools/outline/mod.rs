use std::{
    cell::RefCell,
    fmt::Write,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use rfd::FileDialog;
use slint::{ComponentHandle, Model, ModelNotify, ModelTracker, SharedString, Weak};

use crate::{AppWindow, OutlineState, jobs, pdf::outline};

struct Draft {
    window: Weak<AppWindow>,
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

fn clear_report(state: &OutlineState<'_>) {
    state.set_failed(false);
    state.set_warned(false);
    state.set_message(Default::default());
    state.set_details(Default::default());
}

impl Draft {
    fn edit(&self, change: impl FnOnce(&OutlineState<'_>) -> bool) {
        let Some(window) = self.window.upgrade() else { return };
        let state = window.global::<OutlineState>();
        if !state.get_running() && change(&state) {
            clear_report(&state);
        }
    }

    fn add(&self) {
        self.edit(|_| {
            let mut dialog = FileDialog::new().set_title("添加要转曲的 PDF").add_filter("PDF 文档", &["pdf"]);
            if let Some(dir) = self.paths.borrow().last().and_then(|p| p.parent()) {
                dialog = dialog.set_directory(dir);
            }
            let Some(paths) = dialog.pick_files() else { return false };
            let start = self.row_count();
            let count = paths.len();
            Arc::make_mut(&mut self.paths.borrow_mut()).extend(paths);
            self.notify.row_added(start, count);
            true
        });
    }

    fn remove(&self, index: usize) {
        self.edit(|_| {
            if index >= self.row_count() { return false; }
            Arc::make_mut(&mut self.paths.borrow_mut()).remove(index);
            self.notify.row_removed(index, 1);
            true
        });
    }

    fn clear(&self) {
        self.edit(|_| {
            Arc::make_mut(&mut self.paths.borrow_mut()).clear();
            self.notify.reset();
            true
        });
    }

    fn choose_directory(&self) {
        self.edit(|state| {
            let mut dialog = FileDialog::new().set_title("选择转曲后 PDF 的保存目录");
            {
                let paths = self.paths.borrow();
                if let Some(dir) = self.directory.borrow().as_deref().or_else(|| paths.first().and_then(|p| p.parent())) {
                    dialog = dialog.set_directory(dir);
                }
            }
            let Some(dir) = dialog.pick_folder() else { return false };
            state.set_directory(dir.to_string_lossy().as_ref().into());
            self.directory.replace(Some(dir));
            true
        });
    }

    fn reset_directory(&self) {
        self.edit(|state| {
            self.directory.take();
            state.set_directory(Default::default());
            true
        });
    }

    fn start(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let state = window.global::<OutlineState>();
        if !state.get_can_start() { return; }
        let paths = Arc::clone(&self.paths.borrow());
        let directory = self.directory.borrow().clone();
        clear_report(&state);
        state.set_running(true);
        if let Err(error) = jobs::run(self.window.clone(), move || convert(&paths, directory.as_deref()), finish) {
            state.set_running(false);
            state.set_failed(true);
            state.set_message("无法启动转曲任务。".into());
            state.set_details(error.to_string().into());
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

fn convert(paths: &[PathBuf], directory: Option<&Path>) -> Report {
    let mut report = Report::default();
    let mut failures = String::new();
    for source in paths {
        let result = directory.or_else(|| source.parent())
            .ok_or_else(|| "无法确定源文件所在目录，请选择保存目录。".to_owned())
            .and_then(|dir| outline::convert(source, dir));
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

fn finish(window: AppWindow, report: Report) {
    let state = window.global::<OutlineState>();
    state.set_running(false);
    state.set_failed(report.failed > 0);
    state.set_warned(report.warned > 0);
    let mut message = format!("已保存 {} 个 PDF", report.saved);
    if report.warned > 0 {
        let _ = write!(message, "（其中 {} 个有警告）", report.warned);
    }
    if report.failed > 0 {
        let _ = write!(message, "，{} 个转曲失败", report.failed);
    }
    message.push('。');
    state.set_message(message.into());
    state.set_details(report.details.trim_end().into());
}

pub(crate) fn bind(window: &AppWindow) {
    let state = window.global::<OutlineState>();
    let draft = Rc::new(Draft {
        window: window.as_weak(),
        paths: RefCell::default(),
        directory: RefCell::default(),
        notify: ModelNotify::default(),
    });
    state.set_files(draft.clone().into());
    state.on_add_files({ let d = draft.clone(); move || d.add() });
    state.on_remove_file({ let d = draft.clone(); move |i| d.remove(i as usize) });
    state.on_clear_files({ let d = draft.clone(); move || d.clear() });
    state.on_choose_directory({ let d = draft.clone(); move || d.choose_directory() });
    state.on_reset_directory({ let d = draft.clone(); move || d.reset_directory() });
    state.on_start(move || draft.start());
}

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
        let report = convert(&files, None);
        assert_eq!((report.saved, report.failed), (2, 1), "{}", report.details);
        assert!(report.details.contains("损坏.pdf"));
        for dir in [&first, &second] {
            assert!(dir.path().join("样张_转曲.pdf").is_file());
        }

        let existing = common.path().join("样张_转曲.pdf");
        fs::write(&existing, b"previous output").unwrap();
        let report = convert(&files, Some(common.path()));
        assert_eq!((report.saved, report.failed), (2, 1), "{}", report.details);
        assert_eq!(fs::read(existing).unwrap(), b"previous output");
        for suffix in [2, 3] {
            let name = format!("样张_转曲 ({suffix}).pdf");
            assert!(report.details.contains(&name));
            assert!(common.path().join(name).is_file());
        }
        assert_eq!(fs::read_dir(common.path()).unwrap().count(), 3);
    }
}
