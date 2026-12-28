mod layout;
#[cfg(test)]
mod tests;

use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
};

use arboard::{Clipboard, ImageData};
use rfd::FileDialog;
use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer, Weak};

use crate::{
    AppWindow, ImposeState, jobs,
    pdf::{self, SourceStamp, render::Document},
};
use layout::{Book, Resolution, Settings};

struct Draft {
    window: Weak<AppWindow>,
    source: RefCell<Option<PathBuf>>,
    preview_stamp: Arc<Mutex<Option<SourceStamp>>>,
    // Linux serves the copied image while at least one clipboard handle is alive.
    clipboard: Arc<Mutex<Option<Clipboard>>>,
}

enum Action {
    Preview {
        index: usize,
        width: f32,
        height: f32,
    },
    Copy(usize),
    Save(PathBuf),
}

enum Completed {
    Preview {
        pixels: SharedPixelBuffer<Rgb8Pixel>,
        index: usize,
        count: usize,
        stamp: SourceStamp,
    },
    Notice(String),
}

fn copy_image(book: &Book, doc: &Document, index: usize) -> Result<ImageData<'static>, String> {
    let (rgb, _, _) = book.render(doc, index, Resolution::Output)?;
    let (width, height) = rgb.dimensions();
    Ok(ImageData {
        width: width as usize,
        height: height as usize,
        bytes: image::DynamicImage::ImageRgb8(rgb)
            .into_rgba8()
            .into_raw()
            .into(),
    })
}

fn invalidate(state: &ImposeState<'_>) {
    state.set_sheet_count(0);
    state.set_current(0);
    state.set_bitmap(Image::default());
    state.set_message(Default::default());
    state.set_error(Default::default());
}

impl Draft {
    fn choose(&self, width: f32, height: f32) {
        let Some(win) = self.window.upgrade() else {
            return;
        };
        let state = win.global::<ImposeState>();
        if state.get_running() {
            return;
        }
        let mut dialog = FileDialog::new()
            .add_filter("PDF 文档", &["pdf"])
            .set_title("选择要拼版的 PDF");
        if let Some(dir) = self.source.borrow().as_deref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.pick_file() else {
            return;
        };
        state.set_source_name(path.to_string_lossy().as_ref().into());
        self.source.replace(Some(path));
        invalidate(&state);
        self.start(Action::Preview {
            index: 0,
            width,
            height,
        });
    }

    fn save_as(&self) {
        let Some(win) = self.window.upgrade() else {
            return;
        };
        let state = win.global::<ImposeState>();
        if state.get_running() || state.get_sheet_count() == 0 {
            return;
        }
        let mut dialog = FileDialog::new()
            .set_title("保存全部拼版")
            .add_filter("PDF 文档", &["pdf"]);
        if let Some(path) = self.source.borrow().as_deref() {
            if let Some(dir) = path.parent() {
                dialog = dialog.set_directory(dir);
            }
            if let Some(stem) = path.file_stem() {
                dialog = dialog.set_file_name(format!("{}-拼版.pdf", stem.to_string_lossy()));
            }
        }
        if let Some(path) = dialog.save_file() {
            self.start(Action::Save(path));
        }
    }

    fn start(&self, action: Action) {
        let Some(win) = self.window.upgrade() else {
            return;
        };
        let state = win.global::<ImposeState>();
        if state.get_running() {
            return;
        }
        let Some(path) = self.source.borrow().clone() else {
            return;
        };
        let preview = matches!(action, Action::Preview { .. });
        let expected = *self.preview_stamp.lock().unwrap();
        if !preview && (expected.is_none() || state.get_sheet_count() == 0) {
            return;
        }
        let settings = Settings {
            gap_mm: state.get_gap() as f64,
            cols: state.get_cols() as usize,
            rows: state.get_rows() as usize,
            pages: state.get_pages().to_string(),
            fixed_a4: state.get_paper() == 1,
        };
        let clipboard = self.clipboard.clone();
        state.set_error(Default::default());
        state.set_message(
            match &action {
                Action::Preview { .. } => "正在生成预览…",
                Action::Copy(_) => "正在从源文件生成整图…",
                Action::Save(_) => "正在保存全部拼版…",
            }
            .into(),
        );
        state.set_running(true);
        let run = move |path: &std::path::Path| {
            let stamp = if preview {
                SourceStamp::read(path)?
            } else {
                let stamp = expected.ok_or("请先生成拼版预览。")?;
                stamp.check(path)?;
                stamp
            };
            if let Action::Save(output) = &action {
                pdf::protect_output(output, [path])?;
            }
            let doc = Document::open(path)?;
            let book = Book::new(&doc, settings)?;
            match action {
                Action::Preview {
                    index,
                    width,
                    height,
                } => {
                    let resolution = Resolution::Preview {
                        width: f64::from(width) * 2.0,
                        height: f64::from(height) * 2.0,
                    };
                    let (rgb, _, _) = book.render(&doc, index, resolution)?;
                    stamp.check(path)?;
                    let pixels = SharedPixelBuffer::clone_from_slice(
                        rgb.as_raw(),
                        rgb.width(),
                        rgb.height(),
                    );
                    Ok(Completed::Preview {
                        pixels,
                        index,
                        count: book.count(),
                        stamp,
                    })
                }
                Action::Copy(index) => {
                    let data = copy_image(&book, &doc, index)?;
                    stamp.check(path)?;
                    let (w, h) = (data.width, data.height);
                    let mut handle = clipboard.lock().map_err(|_| "剪贴板不可用。")?;
                    let cb = match handle.as_mut() {
                        Some(cb) => cb,
                        None => handle
                            .insert(Clipboard::new().map_err(|e| format!("无法打开剪贴板：{e}"))?),
                    };
                    cb.set_image(data)
                        .map_err(|e| format!("无法复制整图：{e}"))?;
                    Ok(Completed::Notice(format!(
                        "已复制第 {} 张（{w} × {h} 像素）",
                        index + 1
                    )))
                }
                Action::Save(output) => {
                    book.save(&doc, path, stamp, &output)?;
                    Ok(Completed::Notice(format!(
                        "已保存 {} 张拼版：{}",
                        book.count(),
                        output.display()
                    )))
                }
            }
        };
        let work = move || {
            let result = run(&path);
            let stale =
                result.is_err() && (preview || expected.is_none_or(|s| s.check(&path).is_err()));
            (result, stale)
        };
        let stamp = self.preview_stamp.clone();
        if let Err(err) = jobs::run(win.as_weak(), work, move |win, (result, stale)| {
            if stale {
                *stamp.lock().unwrap() = None;
                invalidate(&win.global::<ImposeState>());
            }
            if let Ok(Completed::Preview { stamp: current, .. }) = &result {
                *stamp.lock().unwrap() = Some(*current);
            }
            finish(win, result);
        }) {
            state.set_running(false);
            state.set_message(Default::default());
            state.set_error(format!("无法启动拼版任务：{err}").into());
        }
    }
}

fn finish(win: AppWindow, result: Result<Completed, String>) {
    let state = win.global::<ImposeState>();
    state.set_running(false);
    state.set_message(Default::default());
    match result {
        Ok(Completed::Preview {
            pixels,
            index,
            count,
            ..
        }) => {
            state.set_bitmap(Image::from_rgb8(pixels));
            state.set_current(index as i32);
            state.set_sheet_count(count as i32);
        }
        Ok(Completed::Notice(message)) => state.set_message(message.into()),
        Err(err) => state.set_error(err.into()),
    }
}

pub(crate) fn bind(window: &AppWindow) {
    let draft = Rc::new(Draft {
        window: window.as_weak(),
        source: RefCell::default(),
        preview_stamp: Arc::default(),
        clipboard: Arc::default(),
    });
    let state = window.global::<ImposeState>();
    state.on_choose({
        let d = draft.clone();
        move |w, h| d.choose(w, h)
    });
    state.on_preview({
        let d = draft.clone();
        move |index, width, height| {
            if let Ok(index) = usize::try_from(index) {
                d.start(Action::Preview {
                    index,
                    width,
                    height,
                });
            }
        }
    });
    state.on_copy_sheet({
        let d = draft.clone();
        move |index| {
            if let Ok(index) = usize::try_from(index) {
                d.start(Action::Copy(index));
            }
        }
    });
    state.on_save(move || draft.save_as());
    let weak = window.as_weak();
    state.on_invalidate(move || {
        if let Some(win) = weak.upgrade() {
            invalidate(&win.global::<ImposeState>());
        }
    });
}
