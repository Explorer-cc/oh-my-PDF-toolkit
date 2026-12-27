pub(super) mod editor;
use rfd::FileDialog;
use std::{cell::RefCell, path::PathBuf};

#[derive(Default)]
pub(super) struct Paths {
    source: RefCell<Option<PathBuf>>,
    output: RefCell<Option<PathBuf>>,
}

impl Paths {
    pub(super) fn source(&self) -> Option<PathBuf> {
        let dialog = FileDialog::new().add_filter("PDF 文档", &["pdf"]).set_title("选择源 PDF");
        let path = dialog.pick_file()?;
        self.source.replace(Some(path.clone()));
        Some(path)
    }

    pub(super) fn output(&self, split: bool, suggested: &str) -> Option<PathBuf> {
        let mut dialog = FileDialog::new();
        if let Some(source) = self.source.borrow().as_ref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(source);
        }
        let path = if split {
            dialog.set_title("选择拆分文件的保存目录").pick_folder()?
        } else {
            dialog.set_title("选择新的 PDF 文件名").add_filter("PDF 文档", &["pdf"]).set_file_name(suggested).save_file()?
        };
        self.output.replace(Some(path.clone()));
        Some(path)
    }

    pub(super) fn snapshot(&self) -> Option<(PathBuf, PathBuf)> {
        Some((self.source.borrow().clone()?, self.output.borrow().clone()?))
    }
}

// Slint generates distinct Rust types for the three globals. Bind identical events
// once, with the originating global fixed at compile time (never the active card).
macro_rules! bind_page_tool {
    ($state:ident, $kind:ident, $name:literal $(, $configure:path, $set_count:ident)? $(; $method:ident)?) => {
        pub(crate) fn bind(window: &crate::AppWindow) {
            use crate::{jobs, pdf::page_ops::{self, Operation}, $state};
            use slint::ComponentHandle;
            use std::rc::Rc;
            let state = window.global::<$state>();
            $($configure(&state);)?
            let paths = Rc::new(super::page_tools::Paths::default());
            state.on_pick_source({
                let ui = window.as_weak();
                let paths = paths.clone();
                move || {
                    let Some(win) = ui.upgrade() else { return };
                    let state = win.global::<$state>();
                    if state.get_running() { return; }
                    let Some(path) = paths.source() else { return };
                    state.set_source(path.to_string_lossy().as_ref().into());
                    state.set_count_label(Default::default());
                    $(state.$set_count(0);)?
                    state.set_failed(false);
                    state.set_message("正在读取页数…".into());
                    state.set_running(true);
                    if let Err(e) = jobs::run(win.as_weak(), move || page_ops::page_count(&path), |win, result| {
                        let state = win.global::<$state>();
                        state.set_running(false);
                        match result {
                            Ok(count) => {
                                state.set_count_label(format!("共 {count} 页").into());
                                $(state.$set_count(count as i32);)?
                                state.set_message(Default::default());
                            }
                            Err(e) => { state.set_failed(true); state.set_message(e.into()); }
                        }
                    }) {
                        state.set_running(false);
                        state.set_failed(true);
                        state.set_message(format!("无法启动任务：{e}").into());
                    }
                }
            });
            state.on_pick_output({
                let ui = window.as_weak();
                let paths = paths.clone();
                move || {
                    let Some(win) = ui.upgrade() else { return };
                    let state = win.global::<$state>();
                    if state.get_running() { return; }
                    if let Some(path) = paths.output(Operation::$kind == Operation::Split, $name) {
                        state.set_output(path.to_string_lossy().as_ref().into());
                        if !state.get_count_label().is_empty() {
                            state.set_message(Default::default());
                            state.set_failed(false);
                        }
                    }
                }
            });
            state.on_submit({
                let ui = window.as_weak();
                move || {
                    let Some(win) = ui.upgrade() else { return };
                    let state = win.global::<$state>();
                    if state.get_running() { return; }
                    let Some((source, output)) = paths.snapshot() else { return };
                    let selector = state.get_selector().to_string();
                    let how=page_ops::SplitBy::Ranges;
                    $(let how=match state.$method() {
                        1=>page_ops::SplitBy::Fixed, 2=>page_ops::SplitBy::Singles,
                        3=>page_ops::SplitBy::Parity, 4=>page_ops::SplitBy::Lines, _=>how,
                    };)?
                    state.set_running(true);
                    state.set_failed(false);
                    state.set_message("正在写入 PDF…".into());
                    if let Err(e) = jobs::run(win.as_weak(), move || match how {
                        page_ops::SplitBy::Ranges => page_ops::execute(Operation::$kind,&source,&selector,&output),
                        _ => page_ops::execute_with(Operation::$kind,&source,&selector,&output,how)
                    }, |win, result| {
                        let state = win.global::<$state>();
                        state.set_running(false);
                        state.set_failed(result.is_err());
                        state.set_message(result.unwrap_or_else(|e| e).into());
                    }) {
                        state.set_running(false);
                        state.set_failed(true);
                        state.set_message(format!("无法启动任务：{e}").into());
                    }
                }
            });
        }
    };
}

pub(super) use bind_page_tool;
