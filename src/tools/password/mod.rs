use std::{cell::RefCell, path::{Path, PathBuf}, rc::Rc};

use rfd::FileDialog;
use slint::ComponentHandle;

use crate::{AppWindow, PasswordState, jobs, pdf::password::{self, Operation}};

fn running(state: &PasswordState<'_>, op: Operation) -> bool {
    match op {
        Operation::Add => state.get_add_running(),
        Operation::Remove => state.get_remove_running(),
    }
}

fn set_running(state: &PasswordState<'_>, op: Operation, value: bool) {
    match op {
        Operation::Add => state.set_add_running(value),
        Operation::Remove => state.set_remove_running(value),
    }
}

fn clear_password(state: &PasswordState<'_>, op: Operation) {
    match op {
        Operation::Add => {
            state.set_new_password(Default::default());
            state.set_confirmation(Default::default());
        }
        Operation::Remove => state.set_known_password(Default::default()),
    }
}

fn feedback(state: &PasswordState<'_>, op: Operation, failed: bool, message: slint::SharedString) {
    match op {
        Operation::Add => { state.set_add_failed(failed); state.set_add_message(message); }
        Operation::Remove => { state.set_remove_failed(failed); state.set_remove_message(message); }
    }
}

fn choose_source(state: &PasswordState<'_>, op: Operation, source: &RefCell<Option<PathBuf>>) {
    if running(state, op) { return; }
    let mut dialog = FileDialog::new().add_filter("PDF 文档", &["pdf"]).set_title(match op {
        Operation::Add => "选择要添加密码的 PDF",
        Operation::Remove => "选择要移除密码的 PDF",
    });
    if let Some(dir) = source.borrow().as_deref().and_then(Path::parent) {
        dialog = dialog.set_directory(dir);
    }
    let Some(path) = dialog.pick_file() else { return; };
    let display = path.to_string_lossy().as_ref().into();
    match op {
        Operation::Add => state.set_add_source(display),
        Operation::Remove => state.set_remove_source(display),
    }
    source.replace(Some(path));
    clear_password(state, op);
    feedback(state, op, false, Default::default());
}

fn save_as(op: Operation, source: &Path) -> Option<PathBuf> {
    let suffix = match op { Operation::Add => "加密", Operation::Remove => "无密码" };
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let mut dialog = FileDialog::new().set_title("另存为新的 PDF 文件")
        .add_filter("PDF 文档", &["pdf"]).set_file_name(format!("{stem}-{suffix}.pdf"));
    if let Some(dir) = source.parent() { dialog = dialog.set_directory(dir); }
    dialog.save_file()
}

fn submit(win: &AppWindow, op: Operation, source: &RefCell<Option<PathBuf>>) {
    let state = win.global::<PasswordState>();
    if running(&state, op) { return; }
    let Some(input) = source.borrow().clone() else { return; };
    let secret = match op {
        Operation::Add => {
            let value = state.get_new_password();
            if value != state.get_confirmation() {
                feedback(&state, op, true, "两次输入的密码不一致。".into());
                return;
            }
            value
        }
        Operation::Remove => state.get_known_password(),
    };
    if secret.is_empty() { return; }
    feedback(&state, op, false, Default::default());
    let Some(output) = save_as(op, &input) else { return; };
    let secret = secret.to_string();
    set_running(&state, op, true);
    let work = move || {
        let warning = password::execute(op, &input, &output, &secret)?;
        let mut message = format!("已保存：{}", output.display());
        if let Some(warning) = warning { message.push('\n'); message.push_str(&warning); }
        Ok(message)
    };
    let finish = move |win: AppWindow, result: Result<String, String>| {
        let state = win.global::<PasswordState>();
        set_running(&state, op, false);
        match result {
            Ok(message) => {
                clear_password(&state, op);
                feedback(&state, op, false, message.into());
            }
            Err(message) => feedback(&state, op, true, message.into()),
        }
    };
    if let Err(err) = jobs::run(win.as_weak(), work, finish) {
        set_running(&state, op, false);
        feedback(&state, op, true, format!("无法启动任务：{err}").into());
    }
}

pub(crate) fn bind(window: &AppWindow) {
    let state = window.global::<PasswordState>();
    for op in [Operation::Add, Operation::Remove] {
        let source = Rc::new(RefCell::new(None));
        let choose = {
            let weak = window.as_weak();
            let source = Rc::clone(&source);
            move || {
                if let Some(win) = weak.upgrade() { choose_source(&win.global::<PasswordState>(), op, &source); }
            }
        };
        let weak = window.as_weak();
        let save = move || {
            if let Some(win) = weak.upgrade() { submit(&win, op, &source); }
        };
        match op {
            Operation::Add => { state.on_choose_add(choose); state.on_submit_add(save); }
            Operation::Remove => { state.on_choose_remove(choose); state.on_submit_remove(save); }
        }
    }
}
