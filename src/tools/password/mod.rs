use crate::{
    AppWindow, PasswordState, jobs,
    pdf::password::{self, Settings},
};
use rfd::FileDialog;
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

fn result(window: &AppWindow, failed: bool, message: String) {
    let s = window.global::<PasswordState>();
    s.set_running(false);
    s.set_failed(failed);
    s.set_message(message.into());
}
fn clear(s: &PasswordState<'_>) {
    s.set_new_password(Default::default());
    s.set_confirmation(Default::default());
    s.set_owner(Default::default());
    s.set_known(Default::default());
}
fn inspect(window: &AppWindow, files: Vec<PathBuf>, known: String) {
    let s = window.global::<PasswordState>();
    s.set_running(true);
    s.set_failed(false);
    s.set_message("检查文档权限…".into());
    if let Err(e) = jobs::run(
        window.as_weak(),
        move || {
            let mut errors = false;
            let lines = files
                .iter()
                .map(|p| {
                    let status = password::inspect(p, &known).unwrap_or_else(|e| {
                        errors = true;
                        e
                    });
                    format!("{}　{status}", p.display())
                })
                .collect::<Vec<_>>();
            (errors, lines.join("\n"))
        },
        |win, (failed, message)| result(&win, failed, message),
    ) {
        result(window, true, e.to_string());
    }
}

fn suggest(path: &Path, suffix: &str) -> String {
    format!(
        "{}_{}.pdf",
        path.file_stem().unwrap_or_default().to_string_lossy(),
        suffix
    )
}

pub(crate) fn bind(window: &AppWindow) {
    let s = window.global::<PasswordState>();
    let paths = Rc::new(RefCell::new(Vec::<PathBuf>::new()));
    s.on_strength(|p| {
        let classes = [
            p.chars().any(char::is_uppercase),
            p.chars().any(char::is_lowercase),
            p.chars().any(|c| c.is_numeric()),
            p.chars().any(|c| !c.is_alphanumeric()),
        ]
        .into_iter()
        .filter(|x| *x)
        .count();
        let n = p.chars().count();
        (if p.is_empty() {
            ""
        } else if n < 8 || p.chars().all(|c| p.starts_with(c)) {
            "强度弱"
        } else if n >= 14 && classes >= 3 {
            "强度较高"
        } else {
            "强度一般"
        })
        .into()
    });
    let weak = window.as_weak();
    let chosen = paths.clone();
    s.on_pick(move || {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<PasswordState>();
        if s.get_running() {
            return;
        }
        let Some(files) = FileDialog::new()
            .add_filter("PDF 文档", &["pdf"])
            .pick_files()
            .filter(|v| !v.is_empty())
        else {
            return;
        };
        clear(&s);
        s.set_source(
            if files.len() == 1 {
                files[0].display().to_string()
            } else {
                format!("已选择 {} 份 PDF，同一批次使用相同密码设置", files.len())
            }
            .into(),
        );
        chosen.replace(files.clone());
        inspect(&win, files, String::new());
    });
    let weak = window.as_weak();
    let selected = paths.clone();
    s.on_check(move || {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<PasswordState>();
        if !s.get_running() {
            inspect(&win, selected.borrow().clone(), s.get_known().to_string());
        }
    });
    let weak = window.as_weak();
    s.on_submit(move || {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<PasswordState>();
        let files = paths.borrow().clone();
        if s.get_running() || files.is_empty() {
            return;
        }
        let mode = s.get_mode();
        let suffix = match mode {
            0 => "加密",
            1 => "无密码",
            _ => "修改密码",
        };
        if mode != 1 && s.get_new_password() != s.get_confirmation() {
            return result(&win, true, "两次密码不一致".into());
        }
        let out = if files.len() == 1 {
            FileDialog::new()
                .add_filter("PDF 文档", &["pdf"])
                .set_file_name(suggest(&files[0], suffix))
                .save_file()
        } else {
            FileDialog::new()
                .set_title("选择整批 PDF 的保存目录")
                .pick_folder()
        };
        let Some(out) = out else {
            return;
        };
        let known = (mode != 0).then(|| s.get_known().to_string());
        let new = (mode != 1).then(|| s.get_new_password().to_string());
        let settings = Settings {
            owner: s.get_owner().to_string(),
            restrict_print: s.get_no_print(),
            restrict_copy: s.get_no_copy(),
            restrict_edit: s.get_no_edit(),
            restrict_annotate: s.get_no_annotate(),
        };
        clear(&s);
        s.set_running(true);
        s.set_message("正在逐份另存…".into());
        s.set_failed(false);
        if let Err(e) = jobs::run(
            win.as_weak(),
            move || {
                let mut errors = 0;
                let mut lines = vec![];
                for input in &files {
                    let output = if files.len() == 1 {
                        out.clone()
                    } else {
                        let name = suggest(input, suffix);
                        match crate::pdf::structure::next_name(&out, name.trim_end_matches(".pdf"))
                        {
                            Ok(path) => path,
                            Err(e) => {
                                errors += 1;
                                lines.push(format!("{}　失败：{e}", input.display()));
                                continue;
                            }
                        }
                    };
                    let status = match password::save(
                        input,
                        &output,
                        known.as_deref(),
                        new.as_deref().map(|v| (v, &settings)),
                    ) {
                        Ok(w) => format!("已保存 {} {}", output.display(), w.unwrap_or_default()),
                        Err(e) => {
                            errors += 1;
                            format!("{}　失败：{e}", input.display())
                        }
                    };
                    lines.push(status);
                }
                (
                    errors > 0,
                    format!(
                        "已保存 {} 份，失败 {errors} 份\n{}",
                        files.len() - errors,
                        lines.join("\n")
                    ),
                )
            },
            |win, (failed, msg)| result(&win, failed, msg),
        ) {
            result(&win, true, e.to_string());
        }
    });
}
