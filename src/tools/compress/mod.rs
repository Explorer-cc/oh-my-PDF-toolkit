use super::bookmarks::common::{self, execute};
use crate::{
    AppWindow, CompressState,
    pdf::{
        page_ops,
        render::Document,
        structure::{
            self,
            compression::{self, Mode, Options},
        },
    },
};
use slint::ComponentHandle;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tempfile::TempDir;

#[derive(Default)]
struct Draft {
    files: Vec<PathBuf>,
    preview: Option<TempDir>,
}
fn status(win: &AppWindow, busy: bool, msg: String) {
    let s = win.global::<CompressState>();
    s.set_busy(busy);
    s.set_message(msg.into());
}
fn options(s: &CompressState<'_>) -> Result<Options, String> {
    if s.get_mode() == 2 && s.get_dpi_limit() >= 0 && s.get_dpi() > s.get_dpi_limit() {
        return Err(format!(
            "图片化最高支持 {} DPI，请降低分辨率。",
            s.get_dpi_limit()
        ));
    }
    let value = s.get_target();
    let limit = if value.trim().is_empty() {
        None
    } else {
        let mb = value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0. && *v < 1e8)
            .ok_or("请输入正数作为目标 MB，留空使用预设档位。")?;
        Some((mb * 1048576.) as u64)
    };
    Ok(Options {
        mode: match s.get_mode() {
            0 => Mode::Lossless,
            2 => Mode::Raster,
            _ => Mode::Smart,
        },
        level: s.get_level() as usize,
        dpi: s.get_dpi() as u32,
        bytes: limit,
    })
}

fn check_limit(win: &AppWindow, draft: &Arc<Mutex<Draft>>) {
    let s = win.global::<CompressState>();
    if s.get_mode() != 2 || s.get_dpi_limit() >= 0 || s.get_busy() {
        return;
    }
    let files = draft.lock().unwrap().files.clone();
    if files.is_empty() {
        return;
    }
    execute(
        win,
        status,
        move || {
            // Unreadable or oversized inputs still receive their individual
            // failure reports without blocking a batch of usable documents.
            let mut limit = 1200;
            for path in &files {
                let result = Document::open(path).and_then(|doc| doc.large_dpi_limit());
                match result {
                    Ok(n) if n >= 36 || files.len() == 1 => limit = limit.min(n),
                    Err(e) if files.len() == 1 => return Err(e),
                    _ => {}
                }
            }
            Ok(limit)
        },
        |win, limit| win.global::<CompressState>().set_dpi_limit(limit as i32),
    );
}

fn reset(s: &CompressState<'_>, draft: &Arc<Mutex<Draft>>) {
    draft.lock().unwrap().preview = None;
    s.set_pages(0);
    s.set_page(1);
    s.set_summary(Default::default());
    s.set_message(Default::default());
    s.set_before(Default::default());
    s.set_after(Default::default());
}
fn view(win: &AppWindow, draft: &Arc<Mutex<Draft>>, page: usize) {
    let (src, out) = {
        let d = draft.lock().unwrap();
        let Some(temp) = d.preview.as_ref() else {
            return;
        };
        (d.files[0].clone(), temp.path().join("preview.pdf"))
    };
    execute(
        win,
        status,
        move || {
            Ok((
                structure::preview(&src, page)?,
                structure::preview(&out, page)?,
            ))
        },
        move |win, (original, result)| {
            let s = win.global::<CompressState>();
            s.set_page(page as i32);
            s.set_before(common::image(original));
            s.set_after(common::image(result));
            s.set_message(s.get_summary());
        },
    );
}

pub(crate) fn bind(win: &AppWindow) {
    let s = win.global::<CompressState>();
    let draft = Arc::new(Mutex::new(Draft::default()));
    let weak = win.as_weak();
    let d = draft.clone();
    s.on_choose(move || {
        let Some(win) = weak.upgrade() else { return };
        let Some(files) = common::select_pdfs() else {
            return;
        };
        let s = win.global::<CompressState>();
        reset(&s, &d);
        s.set_source(format!("已选 {} 份 · {}", files.len(), files[0].display()).into());
        d.lock().unwrap().files = files;
        s.set_dpi_limit(-1);
        check_limit(&win, &d);
    });
    let weak = win.as_weak();
    let d = draft.clone();
    s.on_view(move |page| {
        if let Some(win) = weak.upgrade() {
            view(&win, &d, page as usize);
        }
    });
    let weak = win.as_weak();
    let d = draft.clone();
    s.on_reset(move || {
        if let Some(win) = weak.upgrade() {
            reset(&win.global::<CompressState>(), &d);
            check_limit(&win, &d);
        }
    });
    let weak = win.as_weak();
    s.on_start(move |preview| {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<CompressState>();
        let files = draft.lock().unwrap().files.clone();
        if s.get_busy() || files.is_empty() {
            return;
        }
        let opts = match options(&s) {
            Ok(opts) => opts,
            Err(e) => return status(&win, false, e),
        };
        if preview {
            reset(&s, &draft);
            let d = draft.clone();
            execute(
                &win,
                status,
                move || {
                    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
                    let path = temp.path().join("preview.pdf");
                    let note = compression::compress(&files[0], &path, opts)?;
                    let pages = page_ops::page_count(&path)?;
                    Ok((temp, note, pages))
                },
                move |win, (temp, note, pages)| {
                    let s = win.global::<CompressState>();
                    d.lock().unwrap().preview = Some(temp);
                    s.set_summary(note.into());
                    s.set_pages(pages as i32);
                    view(win, &d, 1);
                },
            );
        } else if files.len() == 1 {
            let Some(out) = common::filename(&files[0], "压缩") else {
                return;
            };
            execute(
                &win,
                status,
                move || {
                    compression::compress(&files[0], &out, opts)
                        .map(|note| format!("{note}\n{}", out.display()))
                },
                |win, msg| status(win, false, msg),
            );
        } else {
            let Some(dir) = common::folder(&files[0]) else {
                return;
            };
            execute(
                &win,
                status,
                move || {
                    Ok(structure::batch(&files, &dir, "压缩", |src, out| {
                        compression::compress(src, out, opts)
                    }))
                },
                |win, msg| status(win, false, msg),
            );
        }
    });
}
