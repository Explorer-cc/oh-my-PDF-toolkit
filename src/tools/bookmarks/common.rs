use crate::AppWindow;
use slint::{Image, Rgb8Pixel, SharedPixelBuffer};
use std::path::{Path, PathBuf};

pub(in crate::tools) fn image(rgb: image::RgbImage) -> Image {
    let pixels =
        SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(rgb.as_raw(), rgb.width(), rgb.height());
    Image::from_rgb8(pixels)
}

pub(in crate::tools) fn select_pdfs() -> Option<Vec<PathBuf>> {
    rfd::FileDialog::new()
        .add_filter("PDF 文档", &["pdf"])
        .pick_files()
        .filter(|v| !v.is_empty())
}

pub(in crate::tools) fn folder(source: &Path) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_directory(source.parent()?)
        .set_title("选择另存目录")
        .pick_folder()
}

pub(in crate::tools) fn filename(source: &Path, suffix: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_directory(source.parent()?)
        .set_file_name(format!(
            "{}_{suffix}.pdf",
            source.file_stem()?.to_string_lossy()
        ))
        .add_filter("PDF 文档", &["pdf"])
        .save_file()
}

pub(in crate::tools) fn execute<T: Send + 'static>(
    win: &AppWindow,
    update: fn(&AppWindow, bool, String),
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
    done: impl FnOnce(&AppWindow, T) + Send + 'static,
) {
    update(win, true, String::new());
    if let Err(e) = crate::jobs::run(
        slint::ComponentHandle::as_weak(win),
        work,
        move |win, result| match result {
            Ok(value) => {
                update(&win, false, String::new());
                done(&win, value);
            }
            Err(e) => update(&win, false, e),
        },
    ) {
        update(win, false, format!("无法启动任务：{e}"));
    }
}
