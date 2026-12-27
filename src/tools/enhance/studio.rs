use crate::{
    AppWindow, ScanControl, ScanView, jobs,
    pdf::{
        self,
        scans::{self, Kind, Region, Settings},
    },
};
use rfd::FileDialog;
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, SharedString, VecModel,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tempfile::TempDir;

#[derive(Clone, Copy)]
pub(crate) struct Field {
    key: &'static str,
    label: &'static str,
    min: i32,
    max: i32,
    default: i32,
    choices: &'static [&'static str],
    flag: bool,
}
impl Field {
    pub fn number(
        key: &'static str,
        label: &'static str,
        min: i32,
        max: i32,
        default: i32,
    ) -> Self {
        Self {
            key,
            label,
            min,
            max,
            default,
            choices: &[],
            flag: false,
        }
    }
    pub fn flag(key: &'static str, label: &'static str, value: bool) -> Self {
        Self {
            flag: true,
            ..Self::number(key, label, 0, 1, i32::from(value))
        }
    }
    pub fn choice(
        key: &'static str,
        label: &'static str,
        choices: &'static [&'static str],
    ) -> Self {
        Self {
            choices,
            ..Self::number(key, label, 0, choices.len() as i32 - 1, 0)
        }
    }
    fn control(self, value: i32) -> ScanControl {
        ScanControl {
            id: self.key.into(),
            label: self.label.into(),
            lo: self.min,
            hi: self.max,
            value,
            flag: self.flag,
            choices: ModelRc::new(VecModel::from(
                self.choices
                    .iter()
                    .map(|&s| SharedString::from(s))
                    .collect::<Vec<_>>(),
            )),
        }
    }
}

struct Draft {
    source: Option<Arc<TempDir>>,
    path: Option<PathBuf>,
    page: usize,
    options: Settings,
    generation: u64,
}
#[derive(Clone)]
pub(crate) struct Studio {
    read: fn(&AppWindow) -> ScanView,
    write: fn(&AppWindow, ScanView),
    fields: Arc<Vec<Field>>,
    draft: Arc<Mutex<Draft>>,
}
impl Studio {
    pub fn new(
        window: &AppWindow,
        kind: Kind,
        fields: Vec<Field>,
        read: fn(&AppWindow) -> ScanView,
        write: fn(&AppWindow, ScanView),
    ) -> Self {
        let mut options = Settings::new(kind);
        for f in &fields {
            options.values.insert(f.key, f.default);
        }
        let controls = fields
            .iter()
            .map(|f| f.control(f.default))
            .collect::<Vec<_>>();
        write(
            window,
            ScanView {
                controls: ModelRc::new(VecModel::from(controls)),
                status: "调整设置后自动更新预览，另存操作会处理全部页。".into(),
                overlay: true,
                ..Default::default()
            },
        );
        Self {
            read,
            write,
            fields: Arc::new(fields),
            draft: Arc::new(Mutex::new(Draft {
                source: None,
                path: None,
                page: 0,
                options,
                generation: 0,
            })),
        }
    }
    fn error(&self, win: &AppWindow, msg: String) {
        let mut view = (self.read)(win);
        view.failed = true;
        view.status = msg.into();
        (self.write)(win, view);
    }

    fn choose(&self, win: &AppWindow) {
        let mut view = (self.read)(win);
        if view.saving || view.busy {
            return;
        }
        let Some(path) = FileDialog::new()
            .add_filter("PDF 文档", &["pdf"])
            .pick_file()
        else {
            return;
        };
        view.source = path.to_string_lossy().as_ref().into();
        view.busy = true;
        view.ready = false;
        view.bitmap = Image::default();
        view.page = 0;
        view.pages = 0;
        view.status = "正在打开 PDF…".into();
        (self.write)(win, view);
        let mut d = self.draft.lock().unwrap();
        d.page = 0;
        d.source = None;
        d.path = Some(path.clone());
        d.options.masks.clear();
        d.options.crop_boxes.clear();
        d.options.overlay = true;
        drop(d);
        let editor = self.clone();
        let work = move || scans::snapshot(&path);
        if let Err(e) = jobs::run(win.as_weak(), work, move |win, result| {
            let mut view = (editor.read)(&win);
            view.busy = false;
            (editor.write)(&win, view);
            match result {
                Ok(source) => {
                    editor.draft.lock().unwrap().source = Some(Arc::new(source));
                    editor.refresh(&win);
                }
                Err(e) => editor.error(&win, e),
            }
        }) {
            let mut view = (self.read)(win);
            view.busy = false;
            (self.write)(win, view);
            self.error(win, e.to_string())
        }
    }

    // Coalesce edits while a worker is rendering. Stale results are never
    // published and there is at most one preview task per card.
    fn refresh(&self, win: &AppWindow) {
        let mut view = (self.read)(win);
        let mut draft = self.draft.lock().unwrap();
        draft.generation += 1;
        let generation = draft.generation;
        let Some(source) = draft.source.clone() else {
            return;
        };
        if view.busy || view.saving {
            return;
        }
        let index = draft.page;
        let settings = draft.options.clone();
        drop(draft);
        view.busy = true;
        view.ready = false;
        view.failed = false;
        view.overlay = settings.overlay;
        view.lines = settings.enabled("lines");
        view.status = "正在更新预览…".into();
        (self.write)(win, view);
        let editor = self.clone();
        let work = move || scans::preview(&source.path().join("source.pdf"), index, &settings);
        if let Err(e) = jobs::run(win.as_weak(), work, move |win, result| {
            let mut view = (editor.read)(&win);
            view.busy = false;
            if editor.draft.lock().unwrap().generation != generation {
                (editor.write)(&win, view);
                editor.refresh(&win);
                return;
            }
            match result {
                Ok((rgb, len, hint)) => {
                    let pixels = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                        rgb.as_raw(),
                        rgb.width(),
                        rgb.height(),
                    );
                    view.bitmap = Image::from_rgb8(pixels);
                    view.ready = true;
                    view.hint = hint.into();
                    view.pages = len as i32;
                    view.page = index as i32 + 1;
                    view.status = "另存时处理全部页面，不覆盖原文件或已有结果。".into();
                }
                Err(e) => {
                    view.bitmap = Image::default();
                    view.failed = true;
                    view.status = e.into();
                    view.hint = "请调整参数后重试。".into();
                }
            }
            (editor.write)(&win, view);
        }) {
            let mut view = (self.read)(win);
            view.busy = false;
            (self.write)(win, view);
            self.error(win, e.to_string())
        }
    }
    fn save(&self, win: &AppWindow) {
        let mut view = (self.read)(win);
        if !view.ready || view.saving || view.busy {
            return;
        }
        let d = self.draft.lock().unwrap();
        let (Some(source), Some(path)) = (d.source.clone(), d.path.clone()) else {
            return;
        };
        let settings = d.options.clone();
        drop(d);
        let suffix = match settings.kind {
            Kind::Crop => "裁剪",
            Kind::Deskew => "校正",
            Kind::Redact => "脱敏",
            Kind::Enhance => "增强",
            Kind::Simulate => "模拟",
        };
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let mut dialog = FileDialog::new()
            .set_file_name(format!("{stem}_{suffix}.pdf"))
            .add_filter("PDF 文档", &["pdf"]);
        if let Some(parent) = path.parent() {
            dialog = dialog.set_directory(parent);
        }
        let Some(output) = dialog.save_file() else {
            return;
        };
        view.saving = true;
        view.status = "正在处理全部页面…".into();
        view.failed = false;
        (self.write)(win, view);
        let editor = self.clone();
        if let Err(e) = jobs::run(
            win.as_weak(),
            move || {
                pdf::protect_output(&output, [path.as_path()])?;
                scans::save(&source.path().join("source.pdf"), &output, &settings)
            },
            move |win, result| {
                let mut view = (editor.read)(&win);
                view.saving = false;
                view.failed = result.is_err();
                view.status = result.unwrap_or_else(|e| e).into();
                (editor.write)(&win, view);
            },
        ) {
            let mut view = (self.read)(win);
            view.saving = false;
            (self.write)(win, view);
            self.error(win, e.to_string())
        }
    }
    fn sync_controls(&self, win: &AppWindow) {
        let view = (self.read)(win);
        let values = self.draft.lock().unwrap().options.values.clone();
        for (i, f) in self.fields.iter().enumerate() {
            let val = values[f.key];
            if view.controls.row_data(i).is_none_or(|row| row.value != val) {
                view.controls.set_row_data(i, f.control(val));
            }
        }
    }
    fn batch(&self, win: &AppWindow) {
        let mut view = (self.read)(win);
        if view.busy || view.saving {
            return;
        }
        let Some(files) = FileDialog::new()
            .set_title("选择批量自动校正的 PDF")
            .add_filter("PDF 文档", &["pdf"])
            .pick_files()
        else {
            return;
        };
        let Some(directory) = FileDialog::new()
            .set_title("选择批量校正输出目录")
            .pick_folder()
        else {
            return;
        };
        let options = self.draft.lock().unwrap().options.clone();
        view.saving = true;
        view.status = format!("正在自动校正 {} 份 PDF…", files.len()).into();
        (self.write)(win, view);
        let editor = self.clone();
        if let Err(e) = jobs::run(
            win.as_weak(),
            move || scans::deskew_batch(&files, &directory, options),
            move |win, (failed, message)| {
                let mut view = (editor.read)(&win);
                view.saving = false;
                view.failed = failed;
                view.status = message.into();
                (editor.write)(&win, view)
            },
        ) {
            let mut view = (self.read)(win);
            view.saving = false;
            (self.write)(win, view);
            self.error(win, e.to_string());
        }
    }
    pub fn adjust(&self, win: &AppWindow, id: &str, v: i32) {
        let Some(f) = self.fields.iter().find(|f| f.key == id) else {
            return;
        };
        let mut draft = self.draft.lock().unwrap();
        let settings = &mut draft.options;
        let value = v.clamp(f.min, f.max);
        if settings.get(id) == value {
            return;
        }
        settings.values.insert(f.key, value);
        if id == "angle" {
            settings.values.insert("auto", 0);
        }
        if matches!(id, "left" | "top" | "right" | "bottom" | "manual") {
            if id != "manual" {
                settings.values.insert("manual", 1);
            }
            settings.crop_boxes.clear();
        }
        drop(draft);
        self.sync_controls(win);
        self.refresh(win);
    }
    pub fn command(&self, win: &AppWindow, cmd: &str, n: i32, ranges: &str) {
        let view = (self.read)(win);
        if view.saving {
            return;
        }
        match cmd {
            "choose" => return self.choose(win),
            "save" => return self.save(win),
            "batch" => return self.batch(win),
            _ => {}
        }
        let mut draft = self.draft.lock().unwrap();
        let page = draft.page;
        let settings = &mut draft.options;
        match cmd {
            "page" if (0..view.pages).contains(&n) => draft.page = n as usize,
            "undo" => {
                if let Some(v) = settings.masks.get_mut(&page) {
                    v.pop();
                }
            }
            "clear" => {
                settings.masks.remove(&page);
            }
            "auto" => {
                settings.crop_boxes.clear();
                settings.overlay = true;
                settings.values.insert("manual", 0);
            }
            "overlay" => settings.overlay = !settings.overlay,
            "apply" => {
                let Some(boxes) = settings.masks.get(&page).filter(|v| !v.is_empty()).cloned()
                else {
                    drop(draft);
                    return self.error(win, "请先在本页框选需要遮挡的区域。".into());
                };
                let targets = match pdf::pages(ranges, view.pages as usize) {
                    Ok(pages) => pages,
                    Err(error) => {
                        drop(draft);
                        return self.error(win, error);
                    }
                };
                for target in targets
                    .into_iter()
                    .collect::<std::collections::BTreeSet<_>>()
                {
                    if target != page {
                        let current = settings.masks.entry(target).or_default();
                        for area in &boxes {
                            if !current.contains(area) {
                                current.push(*area);
                            }
                        }
                    }
                }
            }
            _ => return,
        }
        drop(draft);
        self.sync_controls(win);
        self.refresh(win);
    }
    pub fn region(&self, win: &AppWindow, coords: [f32; 4]) {
        let view = (self.read)(win);
        if !view.ready || view.saving || view.busy {
            return;
        }
        let [a, b, c, d] = coords.map(|n| n.clamp(0., 1.));
        let Ok(region) = Region::new([a.min(c), b.min(d), a.max(c), b.max(d)]) else {
            return;
        };
        let mut draft = self.draft.lock().unwrap();
        let page = draft.page;
        match draft.options.kind {
            Kind::Crop => {
                draft.options.crop_boxes.insert(page, region);
            }
            Kind::Redact => draft.options.masks.entry(page).or_default().push(region),
            _ => return,
        }
        drop(draft);
        self.refresh(win);
    }
}

macro_rules! bind_studio {
    ($state:ident,$feature:ident) => {
        pub(crate) fn bind(window: &crate::AppWindow) {
            use crate::$state;
            use slint::ComponentHandle;
            let studio = super::enhance::studio::Studio::new(
                window,
                crate::pdf::scans::Kind::$feature,
                fields(),
                |win| win.global::<$state>().get_view(),
                |win, view| win.global::<$state>().set_view(view),
            );
            let state = window.global::<$state>();
            state.on_command({
                let weak = window.as_weak();
                let studio = studio.clone();
                move |cmd, n| {
                    if let Some(win) = weak.upgrade() {
                        studio.command(
                            &win,
                            cmd.as_str(),
                            n,
                            win.global::<$state>().get_ranges().as_str(),
                        )
                    }
                }
            });
            state.on_adjust({
                let weak = window.as_weak();
                let studio = studio.clone();
                move |id, value| {
                    if let Some(win) = weak.upgrade() {
                        studio.adjust(&win, id.as_str(), value)
                    }
                }
            });
            let weak = window.as_weak();
            state.on_region(move |a, b, c, d| {
                if let Some(win) = weak.upgrade() {
                    studio.region(&win, [a, b, c, d])
                }
            });
        }
    };
}
pub(crate) use bind_studio;
