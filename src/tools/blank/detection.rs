use std::{fmt::Write as _, fs, io, path::Path, time::SystemTime};

use image::RgbImage;
use tempfile::NamedTempFile;

use crate::pdf::{self, MergeInput, render::Document};

#[derive(Clone, Copy, PartialEq, Eq)]
struct SourceStamp {
    len: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
}

impl SourceStamp {
    fn read(input: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(input)?;
        Ok(Self {
            len: metadata.len(),
            modified: metadata.modified()?,
            created: metadata.created().ok(),
        })
    }

    fn check(&self, input: &Path) -> Result<(), String> {
        match Self::read(input) {
            Ok(current) if current == *self => Ok(()),
            Ok(_) => Err("源文件已更改，请重新预览。".into()),
            Err(e) => Err(format!("无法读取源文件，请重新预览：{e}")),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Choices {
    stamp: Option<SourceStamp>,
    manual: std::collections::BTreeMap<usize, bool>,
}

#[derive(Clone)]
pub(super) struct Plan {
    pub(super) candidates: Vec<usize>,
    pub(super) choices: Choices,
    pub(super) removed: Vec<usize>,
    pub(super) kept: usize,
    pub(super) total: usize,
    selection: MergeInput,
    stamp: SourceStamp,
}

#[derive(Clone, Copy)]
pub(super) struct Options {
    pub white: u8,
    pub ratio: u32,
    pub ignore: u32,
    pub denoise: bool,
    pub text: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            white: 250,
            ratio: 9900,
            ignore: 0,
            denoise: false,
            text: false,
        }
    }
}
#[cfg(test)]
pub(super) fn is_blank(image: &RgbImage, threshold: u8) -> bool {
    classify(
        image,
        Options {
            white: threshold,
            ..Default::default()
        },
    )
}

pub(super) fn classify(image: &RgbImage, options: Options) -> bool {
    let ignored = image.height() * options.ignore.min(45) / 100;
    let rows = image.height() - 2 * ignored;
    let total = u64::from(rows) * u64::from(image.width());
    let allowed = total * u64::from(10000 - options.ratio.min(10000)) / 10000;
    let content = image
        .rows()
        .skip(ignored as usize)
        .take(rows as usize)
        .flatten();
    content
        .filter(|p| p.0.iter().any(|&c| c < options.white))
        .nth(allowed as usize)
        .is_none()
}

fn append_range(s: &mut String, first: usize, last: usize) {
    if !s.is_empty() {
        s.push(',');
    }
    write!(s, "{first}").unwrap();
    if first != last {
        write!(s, "-{last}").unwrap();
    }
}

#[cfg(test)]
pub(super) fn scan(input: &Path, threshold: u8) -> Result<Plan, String> {
    scan_with(
        input,
        Options {
            white: threshold,
            ..Default::default()
        },
        Choices::default(),
    )
}

pub(super) fn scan_with(
    input: &Path,
    options: Options,
    mut choices: Choices,
) -> Result<Plan, String> {
    let stamp = SourceStamp::read(input).map_err(|e| format!("无法读取源文件信息：{e}"))?;
    if choices.stamp != Some(stamp) {
        choices.manual.clear();
    }
    choices.stamp = Some(stamp);
    let document = Document::open(input)?;
    let total = document.len();
    let mut candidates = Vec::new();
    for index in 0..total {
        let n = index + 1;
        let protected = options.text
            && !document
                .page(index)?
                .text()
                .map_err(|e| format!("第 {n} 页无法读取文字层：{e}"))?
                .all()
                .trim()
                .is_empty();
        let blank = !protected
            && (options.white == 0 || {
                let image = document
                    .render_at_dpi(index, 144)
                    .map_err(|e| format!("无法检测第 {n} 页：{e}"))?;
                if options.denoise {
                    classify(&pdf::scans::mean(&image), options)
                } else {
                    classify(&image, options)
                }
            });
        if blank || choices.manual.contains_key(&n) {
            candidates.push(n);
        }
    }
    stamp.check(input)?;
    let mut plan = Plan {
        candidates,
        removed: Vec::new(),
        total,
        kept: total,
        stamp,
        choices,
        selection: MergeInput {
            path: input.into(),
            pages: String::new(),
        },
    };
    plan.rebuild();
    Ok(plan)
}
impl Plan {
    pub fn choices_empty(&self) -> bool {
        self.choices.manual.is_empty()
    }
    pub fn selected(&self, page: usize) -> bool {
        self.choices.manual.get(&page).copied().unwrap_or(true)
    }
    pub fn mark(&mut self, page: i32) {
        for &n in &self.candidates {
            if page > 0 && n != page as usize {
                continue;
            }
            let checked = page == 0 || (page != -2 && !self.selected(n));
            self.choices.manual.insert(n, checked);
        }
        self.rebuild()
    }
    fn rebuild(&mut self) {
        self.removed = self
            .candidates
            .iter()
            .copied()
            .filter(|&n| self.selected(n))
            .collect();
        self.kept = self.total - self.removed.len();
        let mut pages = String::new();
        let mut start = 1;
        for &n in &self.removed {
            if start < n {
                append_range(&mut pages, start, n - 1)
            }
            start = n + 1;
        }
        if start <= self.total {
            append_range(&mut pages, start, self.total)
        }
        self.selection.pages = pages;
    }
    pub fn zoom(&self, page: usize) -> Result<RgbImage, String> {
        let source = &self.selection.path;
        self.stamp.check(source)?;
        let doc = Document::open(source)?;
        let i = page.checked_sub(1).ok_or("页面无效")?;
        let (w, h) = doc.size(i)?;
        let r = 1550. / w.max(h);
        let rgb = doc.render(
            i,
            (w * r).round().max(1.) as u32,
            (h * r).round().max(1.) as u32,
        )?;
        self.stamp.check(source)?;
        Ok(rgb)
    }
}

/// Load just the visible sheet; sheet zero contains the first candidates.
pub(super) fn thumbnails(
    plan: &Plan,
    sheet: usize,
    size: usize,
) -> Result<Vec<(i32, RgbImage)>, String> {
    if !matches!(size, 8 | 12) {
        return Err("每屏可显示 8 或 12 页".into());
    }
    let input = &plan.selection.path;
    plan.stamp.check(input)?;
    let Some(pages) = plan.candidates.chunks(size).nth(sheet) else {
        return Ok(Vec::new());
    };
    let images = render_thumbnails(input, pages);
    plan.stamp.check(input)?;
    images
}

fn render_thumbnails(input: &Path, pages: &[usize]) -> Result<Vec<(i32, RgbImage)>, String> {
    let document = Document::open(input)?;
    pages
        .iter()
        .map(|&page| {
            let index = page - 1;
            let (w, h) = document.size(index)?;
            let (w, h) = (f64::from(w), f64::from(h));
            let scale = (180. / w).min(140. / h);
            let pixels = |pt: f64| (pt * scale).round().max(1.) as u32;
            let number = i32::try_from(page).map_err(|_| "页码过大")?;
            Ok((number, document.render(index, pixels(w), pixels(h))?))
        })
        .collect()
}

pub(super) fn save(input: &Path, output: &Path, plan: &Plan) -> Result<Option<String>, String> {
    if plan.selection.path.as_path() != input {
        return Err("源文件与预览不一致，请重新预览。".into());
    }
    plan.stamp.check(input)?;
    pdf::protect_output(output, [input])?;
    if plan.kept == 0 {
        return Ok(None);
    }

    // qpdf replaces its destination. Stage privately and publish without clobbering.
    let dir = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staged = NamedTempFile::new_in(dir)
        .map_err(|e| format!("无法在输出目录创建文件：{e}"))?
        .into_temp_path();
    let merged = pdf::merge(std::slice::from_ref(&plan.selection), &staged);
    plan.stamp.check(input)?;
    let warning = merged?;
    let retained = (1..=plan.total)
        .filter(|page| plan.removed.binary_search(page).is_err())
        .collect::<Vec<_>>();
    pdf::structure::restore_bookmarks(input, &staged, &retained)?;
    plan.stamp.check(input)?;
    staged.persist_noclobber(output).map_err(|e| {
        format!(
            "无法另存为 {}（不会覆盖已有文件）：{}",
            output.display(),
            e.error
        )
    })?;
    Ok(warning)
}
