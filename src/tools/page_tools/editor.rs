use crate::pdf::{
    self,
    page_edit::{self, Page, images::Layout},
};
use image::RgbImage;
use rfd::FileDialog;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Reorder,
    Delete,
    Rotate,
    Insert,
    Images,
}

#[derive(Default)]
pub(crate) struct Options {
    pub mode: i32,
    pub selector: String,
    pub angle: i32,
    pub before: bool,
    pub replace: usize,
    pub layout: Layout,
}

pub(crate) fn millimeters(s: &str, min: f64) -> Result<f64> {
    s.trim()
        .parse()
        .ok()
        .filter(|n| (min..=5080.).contains(n))
        .ok_or_else(|| format!("请输入 {min} 至 5080 之间的毫米数。"))
}

pub(crate) struct Action {
    name: String,
    i: usize,
    j: usize,
    jump: String,
    paths: Vec<PathBuf>,
    out: Option<PathBuf>,
}

impl Action {
    pub(crate) fn new(
        kind: Kind,
        op: &str,
        a: i32,
        b: i32,
        jump: String,
        dir: Option<&Path>,
    ) -> Option<Self> {
        let mut act = Self {
            name: op.into(),
            i: usize::try_from(a).ok()?,
            j: usize::try_from(b).ok()?,
            jump,
            paths: Vec::new(),
            out: None,
        };
        let mut dialog = FileDialog::new();
        if let Some(dir) = dir {
            dialog = dialog.set_directory(dir)
        }
        match op {
            "pick" if kind == Kind::Images => {
                act.paths = dialog
                    .add_filter("图片", &["png", "jpg", "jpeg"])
                    .pick_files()?
            }
            "pick" if kind == Kind::Reorder => {
                act.paths = dialog.add_filter("PDF", &["pdf"]).pick_files()?
            }
            "pick" => act.paths = vec![dialog.add_filter("PDF", &["pdf"]).pick_file()?],
            "replace" => {
                act.paths = vec![
                    dialog
                        .add_filter("PDF 或图片", &["pdf", "png", "jpg", "jpeg"])
                        .pick_file()?,
                ]
            }
            "save" => {
                let title = match kind {
                    Kind::Delete => "删页",
                    Kind::Insert => "插页",
                    Kind::Reorder => "重排",
                    Kind::Rotate => "旋转",
                    Kind::Images => "图片合并",
                };
                act.out = Some(
                    dialog
                        .add_filter("PDF", &["pdf"])
                        .set_file_name(format!("{title}结果.pdf"))
                        .save_file()?,
                );
            }
            _ => (),
        }
        Some(act)
    }
}

#[derive(Clone, Default)]
pub(crate) struct Editor {
    entries: Vec<Page>,
    offset: usize,
    output: Option<PathBuf>,
    pub ready: bool,
}

fn indices(selector: &str, n: usize) -> Result<Vec<usize>> {
    if selector.trim().is_empty() {
        return Err("请输入页码或范围。".into());
    }
    pdf::pages(selector, n)
}

fn permutation(entries: &[Page], selector: &str) -> Result<Vec<Page>> {
    let sequence = indices(selector, entries.len())?;
    if sequence.len() != entries.len() {
        return Err(format!("请按顺序列出全部 {} 页，每页一次。", entries.len()));
    }
    let mut original = vec![None; entries.len()];
    for page in entries {
        original[page.original] = Some(page)
    }
    sequence
        .into_iter()
        .map(|i| {
            original[i]
                .take()
                .cloned()
                .ok_or_else(|| format!("第 {} 页重复。", i + 1))
        })
        .collect()
}

fn insert_plan(entries: &[Page], settings: &Options) -> Result<Vec<Page>> {
    let original: Vec<_> = entries.iter().filter(|p| !p.blank).collect();
    let n = original.len();
    if n == 0 {
        return Err("请先选择 PDF".into());
    }
    let mut include = vec![false; n];
    match settings.mode {
        0 => {
            if n.is_multiple_of(2) {
                return Err("总页数已为偶数，无需补页。".into());
            }
            include[n - 1] = true;
        }
        1 => {
            for i in indices(&settings.selector, n)? {
                include[i] = true
            }
        }
        2 => {
            let step = settings
                .selector
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|s| *s > 0 && *s <= n)
                .ok_or("间隔须为有效的正整数，且不超过总页数。")?;
            for i in (step - 1..n).step_by(step) {
                include[i] = true
            }
        }
        _ => {
            for (i, page) in original.iter().enumerate() {
                include[i] = page.marked
            }
        }
    }
    if !include.iter().any(|v| *v) {
        return Err("请选择至少一个插入位置。".into());
    }
    let before = settings.mode != 0 && settings.before;
    let mut result = Vec::with_capacity(n * 2);
    for (i, page) in original.into_iter().enumerate() {
        if !before || !include[i] {
            result.push(page.clone())
        }
        if include[i] {
            result.push(Page {
                blank: true,
                marked: false,
                ..page.clone()
            });
            if before {
                result.push(page.clone())
            }
        }
    }
    Ok(result)
}

pub(crate) struct Outcome {
    pub draft: Editor,
    pub thumbs: Option<Vec<(usize, RgbImage)>>,
    pub zoom: Option<(String, RgbImage)>,
    pub message: String,
}

impl Editor {
    pub(crate) fn directory(&self) -> Option<&Path> {
        self.output
            .as_deref()
            .or_else(|| self.entries.first().map(|f| f.src.path.as_path()))
            .and_then(Path::parent)
    }

    fn move_selection(&mut self, jump: &str) -> Result<()> {
        let selected = self.marked();
        let last = self.entries.len().saturating_sub(selected) + 1;
        let at = jump
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=last).contains(n))
            .ok_or_else(|| format!("请输入目标起始位置 1 至 {last}。"))?
            - 1;
        let mut moving = Vec::with_capacity(selected);
        self.entries.retain(|p| {
            if p.marked {
                moving.push(p.clone())
            }
            !p.marked
        });
        self.entries.splice(at..at, moving);
        self.offset = at / 8 * 8;
        Ok(())
    }
    fn select(&mut self, name: &str, selector: &str) -> Result<()> {
        let n = self.entries.len();
        if name == "range" {
            let rows = indices(selector, n)?;
            for p in &mut self.entries {
                p.marked = false
            }
            for i in rows {
                self.entries[i].marked = true
            }
        } else {
            for item in &mut self.entries {
                item.marked = match name {
                    "all" => true,
                    "invert" => !item.marked,
                    _ => false,
                };
            }
        }
        Ok(())
    }
    fn rotate(&mut self, kind: Kind, settings: &Options) -> Result<()> {
        let n = self.entries.len();
        let selected: Vec<usize> = if kind == Kind::Images || settings.mode == 4 {
            (0..n).filter(|i| self.entries[*i].marked).collect()
        } else {
            match settings.mode {
                1 => indices(&settings.selector, n)?,
                2 => (0..n).step_by(2).collect(),
                3 => (1..n).step_by(2).collect(),
                _ => (0..n).collect(),
            }
        };
        if selected.is_empty() {
            return Err("请先勾选要旋转的页面。".into());
        }
        let mut done = vec![false; n];
        for i in selected {
            if !done[i] {
                done[i] = true;
                self.entries[i].rotation =
                    (self.entries[i].rotation + 90 * (settings.angle + 1)) % 360;
            }
        }
        Ok(())
    }
    fn add(&mut self, kind: Kind, paths: Vec<PathBuf>) -> Result<()> {
        if !matches!(kind, Kind::Reorder | Kind::Images) {
            self.entries.clear();
            self.offset = 0;
            self.output = None;
        }
        for path in paths {
            self.entries
                .extend(Page::open(path, kind == Kind::Images, self.entries.len())?);
        }
        Ok(())
    }
    fn save(&mut self, kind: Kind, settings: &Options, path: &Path) -> Result<String> {
        let mut warning = None;
        let mut count = self.entries.len();
        match kind {
            Kind::Delete => {
                let kept: Vec<_> = self.entries.iter().filter(|p| !p.marked).cloned().collect();
                if kept.len() == count || kept.is_empty() {
                    return Err("请至少删除一页，并保留至少一页。".into());
                }
                count = kept.len();
                warning = page_edit::reorder(&kept, path)?;
            }
            Kind::Reorder => {
                if settings.mode == 0 {
                    let ordered = permutation(&self.entries, &settings.selector)?;
                    warning = page_edit::reorder(&ordered, path)?;
                    self.entries = ordered;
                } else {
                    warning = page_edit::reorder(&self.entries, path)?
                }
            }
            Kind::Images => page_edit::save_images(&self.entries, path, &settings.layout)?,
            Kind::Rotate => page_edit::edit(&self.entries, path, None)?,
            Kind::Insert => {
                if !self.ready {
                    return Err("请先预览插页结果。".into());
                }
                page_edit::edit(&self.entries, path, settings.layout.paper)?
            }
        }
        self.output = Some(path.to_owned());
        let message = format!("已另存 {count} 页到 {}", path.display());
        Ok(if let Some(w) = warning {
            format!("{message}\n{w}")
        } else {
            message
        })
    }
    pub(crate) fn apply(mut self, kind: Kind, settings: Options, act: Action) -> Result<Outcome> {
        let mut message = String::new();
        let mut zoom = None;
        let mut redraw = true;
        let op = act.name.as_str();
        let manual = kind == Kind::Reorder && settings.mode == 0;
        let n = self.entries.len();
        match op {
            "pick" => {
                if manual && n > 0 && !settings.selector.trim().is_empty() {
                    self.entries = permutation(&self.entries, &settings.selector)?;
                }
                self.add(kind, act.paths)?
            }
            "clear" => self = Self::default(),
            "refresh" => {
                if kind == Kind::Reorder && !manual && !settings.selector.trim().is_empty() {
                    match permutation(&self.entries, &settings.selector) {
                        Ok(ordered) => self.entries = ordered,
                        Err(e) => message = format!("未应用手动排序，{e}"),
                    }
                }
            }
            "prev" => self.offset = self.offset.saturating_sub(8),
            "next" if self.offset + 8 < n => self.offset += 8,
            "mark" if act.i < n => {
                if self.entries[act.i].blank {
                    return Err("空白页仅作插入位置预览，请选择原页。".into());
                }
                self.entries[act.i].marked = !self.entries[act.i].marked;
                redraw = false;
            }
            "range" | "unmark" | "all" | "invert" => {
                self.select(op, &settings.selector)?;
                redraw = false
            }
            "rotate" => self.rotate(kind, &settings)?,
            "restore" => {
                self.entries.retain(|p| !p.blank);
                for p in &mut self.entries {
                    p.rotation = 0;
                    p.marked = false;
                }
                self.ready = false;
            }
            "reset" => {
                for p in &mut self.entries {
                    if p.marked {
                        p.rotation = 0
                    }
                }
            }
            "remove" => self.entries.retain(|p| !p.marked),
            "sort" => self
                .entries
                .sort_by(|a, b| super::super::compare_file_names(&a.src.path, &b.src.path)),
            "move" if act.i < n && act.j < n => {
                let item = self.entries.remove(act.i);
                self.entries.insert(act.j, item);
            }
            "jump" => self.move_selection(&act.jump)?,
            "reverse" => {
                if manual && !settings.selector.trim().is_empty() {
                    self.entries = permutation(&self.entries, &settings.selector)?;
                }
                self.entries.reverse();
            }
            "replace" => {
                let index = self
                    .entries
                    .iter()
                    .position(|p| p.marked)
                    .ok_or("请先选择一页。")?;
                let path = act.paths.into_iter().next().ok_or("请选择替换来源。")?;
                let image = page_edit::is_picture(&path);
                let mut replacement = Page::open(path, image, 0)?;
                let slot = if image {
                    0
                } else {
                    settings.replace.saturating_sub(1)
                };
                if slot >= replacement.len() {
                    return Err(format!("新文件仅有 {} 页。", replacement.len()));
                }
                let p = &mut replacement[slot];
                p.original = self.entries[index].original;
                self.entries[index] = p.clone();
            }
            "plan" => {
                self.entries = insert_plan(&self.entries, &settings)?;
                self.ready = true;
                let inserted = self.entries.iter().filter(|p| p.blank).count();
                message = format!("将插入 {inserted} 张空白页，浅黄色为插入位置。");
                self.offset = self.entries.iter().position(|p| p.blank).unwrap_or(0) / 8 * 8;
            }
            "zoom" if act.i < n => {
                let page = &self.entries[act.i];
                zoom = Some((
                    format!("{}  ·  第 {} 页", page.src.path.display(), page.index + 1),
                    page_edit::Preview::default().render(page, &settings.layout, 1700)?,
                ));
                redraw = false;
            }
            "save" => {
                let path = act.out.ok_or("未选择保存位置")?;
                message = self.save(kind, &settings, &path)?;
                redraw = false;
            }
            _ => return Err("页面位置无效".into()),
        }
        if kind == Kind::Insert && matches!(op, "mark" | "unmark" | "pick") {
            self.ready = false
        }
        self.offset = self
            .offset
            .min(self.entries.len().saturating_sub(1) / 8 * 8);
        let mut thumbs = None;
        if redraw {
            let mut pixels = vec![];
            if !manual {
                let mut preview = page_edit::Preview::default();
                for (i, p) in self.entries.iter().enumerate().skip(self.offset).take(8) {
                    if p.blank {
                        continue;
                    }
                    match preview.render(p, &settings.layout, 300) {
                        Ok(bitmap) => pixels.push((i, bitmap)),
                        Err(e) => return Err(format!("无法预览第 {} 页：{e}", i + 1)),
                    }
                }
            }
            if kind == Kind::Images {
                self.ready = true
            }
            thumbs = Some(pixels);
        }
        Ok(Outcome {
            draft: self,
            thumbs,
            zoom,
            message,
        })
    }

    pub(crate) fn total(&self) -> i32 {
        self.entries.len() as i32
    }
    pub(crate) fn offset(&self) -> i32 {
        self.offset as i32
    }
    pub(crate) fn marked(&self) -> usize {
        self.entries.iter().filter(|p| p.marked).count()
    }
    pub(crate) fn manual_order(&self) -> String {
        use std::fmt::Write;
        let mut order = String::new();
        let mut remaining = self.entries.as_slice();
        while let Some(page) = remaining.first() {
            if !order.is_empty() {
                order.push(',')
            }
            let start = page.original + 1;
            let len = remaining
                .iter()
                .enumerate()
                .take_while(|(i, p)| p.original + 1 == start + i)
                .count();
            write!(order, "{start}").unwrap();
            if len > 1 {
                write!(order, "-{}", start + len - 1).unwrap()
            }
            remaining = &remaining[len..];
        }
        order
    }
    pub(crate) fn source(&self) -> String {
        let Some(page) = self.entries.first() else {
            return String::new();
        };
        let path = &page.src.path;
        if self.entries.iter().any(|p| p.src.path != *path) {
            format!("多份文件 · {} 等", path.display())
        } else {
            format!("{} · 共 {} 页", path.display(), self.entries.len())
        }
    }
    pub(crate) fn tiles(
        &self,
        pixels: Option<Vec<(usize, RgbImage)>>,
        old: slint::ModelRc<crate::PageTile>,
    ) -> slint::ModelRc<crate::PageTile> {
        use slint::Model;
        if pixels.as_ref().is_some_and(Vec::is_empty)
            && !self
                .entries
                .iter()
                .skip(self.offset)
                .take(8)
                .any(|p| p.blank)
        {
            return Default::default();
        }
        if pixels.is_none() && old.row_count() == 0 {
            return old;
        }
        let tiles: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(8)
            .map(|(i, p)| {
                let name = p.src.path.file_name().unwrap_or_default().to_string_lossy();
                let caption = if p.blank {
                    format!("{} · 插入空白页", i + 1)
                } else if p.rotation != 0 {
                    format!("{} · 旋转 {}°", i + 1, p.rotation)
                } else if page_edit::is_picture(&p.src.path) {
                    format!("{} · {name}", i + 1)
                } else {
                    format!("{} · 原{} · {name}", i + 1, p.index + 1)
                };
                let bitmap = if let Some(thumbs) = &pixels {
                    thumbs
                        .iter()
                        .find(|(id, _)| *id == i)
                        .map(|(_, rgb)| to_image(rgb))
                        .unwrap_or_default()
                } else {
                    old.row_data(i - self.offset)
                        .map(|t| t.bitmap)
                        .unwrap_or_default()
                };
                crate::PageTile {
                    number: i as i32,
                    caption: caption.into(),
                    marked: p.marked,
                    blank: p.blank,
                    bitmap,
                }
            })
            .collect();
        slint::ModelRc::new(slint::VecModel::from(tiles))
    }
}

pub(crate) fn to_image(rgb: &RgbImage) -> slint::Image {
    slint::Image::from_rgb8(slint::SharedPixelBuffer::clone_from_slice(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
    ))
}

// Each invocation closes over its own draft and state type. An inactive card
// receives its own thumbnails and result even if a different card is open.
macro_rules! bind_editor {
    ($state:ident, $kind:ident, $options:path, $update:path $(, $setup:path)?) => {
        pub(crate) fn bind(window: &crate::AppWindow) {
            use super::page_tools::editor::{Action, Editor, Kind, to_image};
            use slint::ComponentHandle;
            use std::sync::{Arc, Mutex};
            $($setup(&window.global::<crate::$state>());)?
            let history = Arc::new(Mutex::new(Editor::default()));
            let weak = window.as_weak();
            window.global::<crate::$state>().on_act(move |op, i, j| {
                let Some(win) = weak.upgrade() else { return };
                let state = win.global::<crate::$state>();
                if state.get_busy() {
                    return;
                }
                if op == "close" {
                    state.set_zoomed(false);
                    state.set_zoom(Default::default());
                    return;
                }
                let kind = Kind::$kind;
                let options = match $options(&state, op.as_str()) {
                    Ok(settings) => settings,
                    Err(e) => {
                        state.set_failed(true);
                        state.set_message(e.into());
                        return;
                    }
                };
                let editor = history.lock().unwrap().clone();
                let Some(action) = Action::new(
                    kind,
                    op.as_str(),
                    i,
                    j,
                    state.get_jump().to_string(),
                    editor.directory(),
                ) else {
                    return;
                };
                state.set_busy(true);
                let history = history.clone();
                let name = op.to_string();
                if let Err(e) = crate::jobs::run(
                    win.as_weak(),
                    move || editor.apply(kind, options, action),
                    move |win, result| {
                        let state = win.global::<crate::$state>();
                        state.set_busy(false);
                        state.set_failed(result.is_err());
                        match result {
                            Ok(done) => {
                                let next = done.draft;
                                state.set_total(next.total());
                                state.set_offset(next.offset());
                                state.set_marked(next.marked() as i32);
                                state.set_source(next.source().into());
                                state.set_tiles(next.tiles(done.thumbs, state.get_tiles()));
                                if let Some((caption, rgb)) = done.zoom {
                                    state.set_zoom_caption(caption.into());
                                    state.set_zoom(to_image(&rgb));
                                    state.set_zoomed(true);
                                }
                                state.set_message(done.message.into());
                                $update(&state, &next, name.as_str());
                                *history.lock().unwrap() = next;
                            }
                            Err(e) => state.set_message(e.into()),
                        }
                    },
                ) {
                    state.set_busy(false);
                    state.set_failed(true);
                    state.set_message(e.to_string().into());
                }
            });
        }
    };
}
pub(crate) use bind_editor;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::render::Document;
    use std::fs;
    fn fixture(dir: &Path) -> PathBuf {
        let source = dir.join("三页.pdf");
        fs::write(&source, include_bytes!("testdata/labels.pdf")).unwrap();
        source
    }

    #[test]
    fn rotation_and_insertion_keep_page_size_and_original_order() {
        let tmp = tempfile::tempdir().unwrap();
        let src = fixture(tmp.path());
        let mut editor = Editor::default();
        editor.add(Kind::Rotate, vec![src.clone()]).unwrap();
        let (w, h) = Document::open(&src).unwrap().size(0).unwrap();
        editor
            .rotate(
                Kind::Rotate,
                &Options {
                    mode: 1,
                    selector: "1,1".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(editor.entries[0].rotation, 90);
        assert_eq!(editor.entries[1].rotation, 0);
        let rotated = tmp.path().join("rotated.pdf");
        page_edit::edit(&editor.entries, &rotated, None).unwrap();
        let doc = Document::open(&rotated).unwrap();
        assert_eq!(doc.size(0).unwrap(), (h, w));
        assert_eq!(doc.size(1).unwrap(), (w, h));
        let pages = Page::open(rotated, false, 0).unwrap();
        let plan = insert_plan(
            &pages,
            &Options {
                mode: 1,
                before: true,
                selector: "1,3".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            plan.iter().map(|p| p.blank).collect::<Vec<_>>(),
            [true, false, false, true, false]
        );
        let out = tmp.path().join("blank.pdf");
        page_edit::edit(&plan, &out, None).unwrap();
        let out = Document::open(&out).unwrap();
        assert_eq!(out.len(), 5);
        assert_eq!(out.size(0).unwrap(), (h, w));
        assert!(
            out.render(0, 144, 144)
                .unwrap()
                .pixels()
                .all(|p| p.0 == [255; 3])
        );
        assert_eq!(
            out.render(1, 144, 144).unwrap(),
            doc.render(0, 144, 144).unwrap()
        );
        assert_eq!(out.size(3).unwrap(), (w, h));
        assert_eq!(insert_plan(&pages, &Options::default()).unwrap().len(), 4);
        assert_eq!(
            insert_plan(
                &pages,
                &Options {
                    mode: 2,
                    selector: "2".into(),
                    ..Default::default()
                }
            )
            .unwrap()
            .len(),
            4
        );
    }

    #[test]
    fn bookmark_stays_on_same_content_after_inserting_at_the_front() {
        use crate::pdf::structure::outlines::{Entry, load, save};
        let dir = tempfile::tempdir().unwrap();
        let src = fixture(dir.path());
        let bookmarked = dir.path().join("with-bookmark.pdf");
        let result = dir.path().join("with-blank.pdf");
        save(
            &src,
            &bookmarked,
            &[Entry {
                title: "第二章".into(),
                level: 1,
                page: 2,
                ..Default::default()
            }],
        )
        .unwrap();
        let pages = Page::open(bookmarked, false, 0).unwrap();
        let plan = insert_plan(
            &pages,
            &Options {
                mode: 1,
                before: true,
                selector: "1".into(),
                ..Default::default()
            },
        )
        .unwrap();
        page_edit::edit(&plan, &result, Some([210., 297.])).unwrap();
        let (count, entries) = load(&result).unwrap();
        assert_eq!(count, 4);
        assert_eq!(entries[0].page, 3);
        assert_eq!(entries[0].title, "第二章");
    }

    #[test]
    fn selection_move_across_files_uses_original_ordinals() {
        let dir = tempfile::tempdir().unwrap();
        let src = fixture(dir.path());
        let other = dir.path().join("other.pdf");
        fs::copy(&src, &other).unwrap();
        let mut editor = Editor::default();
        editor.add(Kind::Reorder, vec![src, other]).unwrap();
        editor.select("range", "2,5").unwrap();
        editor.move_selection("1").unwrap();
        assert_eq!(editor.manual_order(), "2,5,1,3-4,6");
        assert_eq!(
            indices(&editor.manual_order(), 6).unwrap(),
            [1, 4, 0, 2, 3, 5]
        );
        assert!(permutation(&editor.entries, "1,1,2-5").is_err());
        let ordered = permutation(&editor.entries, "1-6").unwrap();
        assert_eq!(
            ordered.iter().map(|p| p.index).collect::<Vec<_>>(),
            [0, 1, 2, 0, 1, 2]
        );
        let out = dir.path().join("reordered.pdf");
        page_edit::reorder(&editor.entries, &out).unwrap();
        assert_eq!(Document::open(&out).unwrap().len(), 6);
        let deleted = dir.path().join("deleted.pdf");
        editor
            .save(Kind::Delete, &Options::default(), &deleted)
            .unwrap();
        assert_eq!(Document::open(&deleted).unwrap().len(), 4);
        editor.select("all", "").unwrap();
        assert!(
            editor
                .save(
                    Kind::Delete,
                    &Options::default(),
                    &dir.path().join("empty.pdf")
                )
                .is_err()
        );
    }

    fn action(op: &str, i: usize, j: usize) -> Action {
        Action {
            name: op.into(),
            i,
            j,
            jump: String::new(),
            paths: vec![],
            out: None,
        }
    }

    #[test]
    fn manual_grid_drag_reverse_replace_and_save_use_one_page_order() {
        let dir = tempfile::tempdir().unwrap();
        let src = fixture(dir.path());
        let mut pick = action("pick", 0, 0);
        pick.paths.push(src.clone());
        let manual = Options::default();
        let first = Editor::default()
            .apply(Kind::Reorder, manual, pick)
            .unwrap();
        assert!(first.thumbs.unwrap().is_empty());
        assert_eq!(first.draft.manual_order(), "1-3");
        let grid = |e: Editor, a| {
            e.apply(
                Kind::Reorder,
                Options {
                    mode: 1,
                    selector: "3,1-2".into(),
                    ..Default::default()
                },
                a,
            )
            .unwrap()
        };
        let second = grid(first.draft, action("refresh", 0, 0));
        assert_eq!(second.thumbs.unwrap().len(), 3);
        assert_eq!(second.draft.manual_order(), "3,1-2");
        let moved = grid(second.draft, action("move", 2, 0));
        assert_eq!(moved.draft.manual_order(), "2-3,1");
        let flipped = grid(moved.draft, action("reverse", 0, 0));
        assert_eq!(flipped.draft.manual_order(), "1,3,2");
        let marked = grid(flipped.draft, action("mark", 1, 0));
        let mut replace = action("replace", 0, 0);
        replace.paths.push(src.clone());
        let fixed = grid(marked.draft, replace);
        assert_eq!(fixed.draft.entries[1].original, 2);
        assert_eq!(fixed.draft.entries[1].index, 0);
        let out = dir.path().join("mixed.pdf");
        let mut save = action("save", 0, 0);
        save.out = Some(out.clone());
        let _ = grid(fixed.draft, save);
        let doc = Document::open(&out).unwrap();
        assert_eq!(doc.len(), 3);
        assert_eq!(
            doc.render(1, 200, 200).unwrap(),
            doc.render(0, 200, 200).unwrap()
        );
    }

    #[test]
    fn edited_source_rejected_without_output() {
        let dir = tempfile::tempdir().unwrap();
        let src = fixture(dir.path());
        let pages = Page::open(src.clone(), false, 0).unwrap();
        fs::write(src, "changed").unwrap();
        let out = dir.path().join("new.pdf");
        assert!(page_edit::edit(&pages, &out, None).is_err());
        assert!(page_edit::reorder(&pages, &out).is_err());
        assert!(!out.exists());
    }
}
