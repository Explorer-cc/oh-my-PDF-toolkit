use crate::{
    AppWindow, MarkOptions, MarkView, NumberingState, StampState, jobs,
    pdf::{
        marks::{self, Job, Mode, Numbering, Style, Watermark},
        page_ops, structure,
    },
};
use rfd::FileDialog;
use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

pub(super) fn defaults(numbers: bool) -> MarkOptions {
    MarkOptions {
        ink: if numbers { "#242424" } else { "#707070" }.into(),
        points: if numbers { 12 } else { 40 },
        first: 1,
        start: 1,
        digits: 6,
        anchor: 7,
        margin_x: 12,
        margin_y: 10,
        center_x: 0.5,
        center_y: 0.5,
        angle: if numbers { 0 } else { 35 },
        opacity: 28,
        gap: 18,
        picture_width: 55,
        content: "内部资料".into(),
        template: "{num} / {total}".into(),
        ..Default::default()
    }
}
#[derive(Default)]
struct Data {
    files: Vec<PathBuf>,
    which: usize,
    page: usize,
    picture: Option<PathBuf>,
    revision: u64,
    active: bool,
}
#[derive(Clone)]
pub(super) struct Draft {
    window: slint::Weak<AppWindow>,
    numbers: bool,
    data: Arc<Mutex<Data>>,
}
fn offset(files: &[PathBuf], job: &Job) -> Result<usize, String> {
    let Mode::Number(n) = &job.mode else {
        return Ok(0);
    };
    if n.format != 6 {
        return Ok(0);
    }
    files.iter().try_fold(0, |sum, path| {
        Ok(sum + page_ops::page_count(path)?.saturating_sub(n.first - 1))
    })
}
fn save(files: &[PathBuf], target: PathBuf, job: Job) -> Result<String, String> {
    if files.len() == 1 {
        marks::save(&files[0], &target, &job, 0)?;
        return Ok(format!("已另存 {}", target.display()));
    }
    let mut offset = 0;
    let mut report = vec![];
    for path in files {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let output = structure::next_name(&target, &format!("{stem}_页码"))?;
        match marks::save(path, &output, &job, offset) {
            Ok(count) => {
                if let Mode::Number(ref n) = job.mode
                    && n.format == 6
                {
                    offset += count.saturating_sub(n.first - 1)
                }
                report.push(format!("已保存 {}", output.display()));
            }
            Err(e) => {
                report.push(format!("未保存 {}：{e}", path.display()));
                if matches!(&job.mode,Mode::Number(n) if n.format==6) {
                    report.push("连续编号已停止，后续文件未处理。".into());
                    break;
                }
            }
        }
    }
    Ok(report.join("\n"))
}
impl Draft {
    pub(super) fn new(w: &AppWindow, numbers: bool) -> Self {
        Self {
            window: w.as_weak(),
            numbers,
            data: Default::default(),
        }
    }
    fn view(&self, w: &AppWindow) -> MarkView {
        if self.numbers {
            w.global::<NumberingState>().get_view()
        } else {
            w.global::<StampState>().get_view()
        }
    }
    fn set(&self, w: &AppWindow, v: MarkView) {
        if self.numbers {
            w.global::<NumberingState>().set_view(v)
        } else {
            w.global::<StampState>().set_view(v)
        }
    }
    fn settings(&self, w: &AppWindow, data: &Data) -> Result<Job, String> {
        let o = if self.numbers {
            w.global::<NumberingState>().get_options()
        } else {
            w.global::<StampState>().get_options()
        };
        let style = Style {
            font: o.font.to_string(),
            size: o.points,
            color: o.ink.to_string(),
            angle: o.angle,
            bold: o.bold,
        };
        let mode = if self.numbers {
            Mode::Number(Numbering {
                format: o.kind,
                template: o.template.to_string(),
                first: o.first.max(1) as usize,
                start: o.start.max(1) as usize,
                anchor: o.anchor,
                mx: o.margin_x,
                my: o.margin_y,
                mirror: o.mirror,
                prefix: o.prefix.to_string(),
                suffix: o.suffix.to_string(),
                digits: o.digits.clamp(1, 12) as usize,
            })
        } else {
            Mode::Watermark(Watermark {
                pages: o.pages.to_string(),
                text: o.content.to_string(),
                image: if o.picture {
                    Some(data.picture.clone().ok_or("请选择水印图片。")?)
                } else {
                    None
                },
                opacity: o.opacity,
                width: o.picture_width,
                x: o.center_x,
                y: o.center_y,
                below: o.below,
                tile: o.tile,
                gap: o.gap,
            })
        };
        Ok(Job { style, mode })
    }
    pub(super) fn action(&self, action: &str) {
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let mut v = self.view(&w);
        if v.saving {
            return;
        }
        let mut data = self.data.lock().unwrap();
        match action {
            "open" => {
                let dialog = FileDialog::new().add_filter("PDF 文档", &["pdf"]);
                let Some(files) = (if self.numbers {
                    dialog.pick_files()
                } else {
                    dialog.pick_file().map(|f| vec![f])
                }) else {
                    return;
                };
                data.files = files;
                data.which = 0;
                data.page = 0;
                v.bitmap = Image::default();
                v.pages = 0;
            }
            "picture" => {
                let Some(p) = FileDialog::new()
                    .add_filter("水印图片", &["jpg", "jpeg", "png"])
                    .pick_file()
                else {
                    return;
                };
                v.picture_name = p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .as_ref()
                    .into();
                data.picture = Some(p);
            }
            "prev" => data.page = data.page.saturating_sub(1),
            "next" if data.page + 1 < v.pages as usize => data.page += 1,
            "prev-file" | "next-file" | "earlier" | "later" => {
                let i = data.which;
                let j = if action == "prev-file" || action == "earlier" {
                    i.saturating_sub(1)
                } else {
                    i + 1
                };
                if j >= data.files.len() {
                    return;
                }
                if action == "earlier" || action == "later" {
                    data.files.swap(i, j);
                } else {
                    data.page = 0;
                    v.bitmap = Image::default();
                    v.pages = 0;
                }
                data.which = j;
            }
            "save" if v.ready && !v.pending && !data.files.is_empty() => {
                let files = data.files.clone();
                let Ok(job) = self.settings(&w, &data) else {
                    return;
                };
                let target = if files.len() > 1 {
                    FileDialog::new().pick_folder()
                } else {
                    let name = files[0].file_stem().unwrap_or_default().to_string_lossy();
                    let suffix = if self.numbers { "页码" } else { "水印" };
                    FileDialog::new()
                        .set_file_name(format!("{name}_{suffix}.pdf"))
                        .add_filter("PDF 文档", &["pdf"])
                        .save_file()
                };
                let Some(target) = target else { return };
                v.saving = true;
                v.status = "正在另存…".into();
                self.set(&w, v.clone());
                let this = self.clone();
                if let Err(e) = jobs::run(
                    w.as_weak(),
                    move || save(&files, target, job),
                    move |win, msg| {
                        let mut view = this.view(&win);
                        view.saving = false;
                        view.status = msg.unwrap_or_else(|e| format!("保存失败：{e}")).into();
                        this.set(&win, view);
                    },
                ) {
                    v.saving = false;
                    v.status = e.to_string().into();
                    self.set(&w, v);
                }
                return;
            }
            "refresh" => (),
            _ => return,
        }
        if data.files.is_empty() {
            self.set(&w, v);
            return;
        }
        v.files = data.files.len() as i32;
        v.file = data.which as i32 + 1;
        v.path = data.files[data.which].to_string_lossy().as_ref().into();
        v.page = data.page as i32 + 1;
        v.ready = false;
        v.pending = true;
        v.status = "正在更新预览…".into();
        data.revision += 1;
        let rev = data.revision;
        drop(data);
        self.set(&w, v);
        let this = self.clone();
        slint::Timer::single_shot(Duration::from_millis(220), move || this.start(rev));
    }
    fn start(&self, rev: u64) {
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let mut data = self.data.lock().unwrap();
        if data.active || rev != data.revision {
            return;
        }
        let job = match self.settings(&w, &data) {
            Ok(job) => job,
            Err(msg) => {
                let mut v = self.view(&w);
                v.pending = false;
                v.status = msg.into();
                v.bitmap = Image::default();
                self.set(&w, v);
                return;
            }
        };
        let paths = data.files[..=data.which].to_vec();
        let index = data.page;
        data.active = true;
        drop(data);
        let this = self.clone();
        if let Err(e) = jobs::run(
            w.as_weak(),
            move || {
                let (last, prev) = paths.split_last().ok_or("请选择 PDF")?;
                marks::preview(last, &job, offset(prev, &job)?, index)
            },
            move |win, res| {
                let mut data = this.data.lock().unwrap();
                data.active = false;
                let current = data.revision;
                drop(data);
                if current != rev {
                    this.start(current);
                    return;
                }
                let mut v = this.view(&win);
                v.pending = false;
                match res {
                    Ok((rgb, count)) => {
                        v.pages = count as i32;
                        v.page = v.page.min(v.pages);
                        v.bitmap =
                            Image::from_rgb8(SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                                rgb.as_raw(),
                                rgb.width(),
                                rgb.height(),
                            ));
                        v.status = if this.numbers {
                            "按当前文件顺序另存。Bates 模式在各文件间连续编号。"
                        } else {
                            "按页面可见尺寸定位。置于正文下方的水印可能被不透明背景遮挡。"
                        }
                        .into();
                        v.ready = true;
                    }
                    Err(e) => {
                        v.status = e.into();
                        v.bitmap = Image::default();
                        v.ready = false;
                    }
                }
                this.set(&win, v);
            },
        ) {
            self.data.lock().unwrap().active = false;
            let mut v = self.view(&w);
            v.pending = false;
            v.status = e.to_string().into();
            self.set(&w, v);
        }
    }
}
