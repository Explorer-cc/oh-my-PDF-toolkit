use super::bookmarks::common::{self, execute};
use crate::{
    AppWindow, MetadataState,
    pdf::structure::{self, info},
};
use slint::ComponentHandle;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

fn status(win: &AppWindow, busy: bool, msg: String) {
    let s = win.global::<MetadataState>();
    s.set_busy(busy);
    s.set_message(msg.into());
}

pub(crate) fn bind(win: &AppWindow) {
    let draft = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let s = win.global::<MetadataState>();
    s.set_details("选择 PDF 查看版本、页数、大小、加密状态、时间和生成工具。".into());
    s.set_message("支持批量另存，不覆盖源文件。".into());
    let weak = win.as_weak();
    let d = draft.clone();
    s.on_pick(move || {
        let Some(win) = weak.upgrade() else { return };
        let Some(paths) = common::select_pdfs() else {
            return;
        };
        let d = d.clone();
        execute(
            &win,
            status,
            move || {
                let mut details = Vec::new();
                let mut first = None;
                let mut editable = false;
                for (i, p) in paths.iter().enumerate() {
                    match info::inspect(p) {
                        Ok(meta) => {
                            details.push(meta.summary);
                            editable |= meta.editable;
                            if i == 0 {
                                first = Some(meta.values);
                            }
                        }
                        Err(e) => details.push(format!("{}  {e}", p.display())),
                    }
                }
                Ok((
                    paths,
                    details.join("\n\n"),
                    editable,
                    first.unwrap_or_default(),
                ))
            },
            move |win, (paths, details, editable, [title, author, subject, words])| {
                let s = win.global::<MetadataState>();
                s.set_doc_title(title.into());
                s.set_author(author.into());
                s.set_subject(subject.into());
                s.set_keywords(words.into());
                s.set_modify_title(false);
                s.set_modify_author(false);
                s.set_modify_subject(false);
                s.set_modify_keywords(false);
                s.set_clear(false);
                s.set_writable(editable);
                s.set_source(format!("已选 {} 份", paths.len()).into());
                s.set_details(details.into());
                *d.lock().unwrap() = paths;
            },
        );
    });
    let weak = win.as_weak();
    s.on_save(move || {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<MetadataState>();
        let paths = draft.lock().unwrap().clone();
        if paths.is_empty() {
            return;
        }
        let changes = info::Changes {
            clear: s.get_clear(),
            fields: [
                s.get_modify_title().then(|| s.get_doc_title().to_string()),
                s.get_modify_author().then(|| s.get_author().to_string()),
                s.get_modify_subject().then(|| s.get_subject().to_string()),
                s.get_modify_keywords()
                    .then(|| s.get_keywords().to_string()),
            ],
        };
        if paths.len() == 1 {
            let Some(out) = common::filename(&paths[0], "文档信息") else {
                return;
            };
            execute(
                &win,
                status,
                move || info::save(&paths[0], &out, &changes).map(|_| out),
                |win, out| status(win, false, format!("已保存 {}", out.display())),
            );
        } else {
            let Some(dir) = common::folder(&paths[0]) else {
                return;
            };
            execute(
                &win,
                status,
                move || {
                    Ok(structure::batch(
                        &paths,
                        &dir,
                        "文档信息",
                        |src, out| info::save(src, out, &changes),
                    ))
                },
                |win, msg| status(win, false, msg),
            );
        }
    });
}
