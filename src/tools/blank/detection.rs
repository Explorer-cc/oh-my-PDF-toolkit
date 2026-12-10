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
        Ok(Self { len: metadata.len(), modified: metadata.modified()?, created: metadata.created().ok() })
    }

    fn check(&self, input: &Path) -> Result<(), String> {
        match Self::read(input) {
            Ok(current) if current == *self => Ok(()),
            Ok(_) => Err("源文件已更改，请重新预览。".into()),
            Err(e) => Err(format!("无法读取源文件，请重新预览：{e}")),
        }
    }
}

pub(super) struct Plan {
    pub(super) removed: Vec<usize>,
    pub(super) kept: usize,
    pub(super) total: usize,
    selection: MergeInput,
    stamp: SourceStamp,
}

pub(super) fn is_blank(image: &RgbImage, threshold: u8) -> bool {
    // white / total >= 99 / 100 iff nonwhite <= floor(total / 100).
    let allowed = image.as_raw().len() / 3 / 100;
    image.pixels().filter(|p| p.0.iter().any(|&c| c < threshold)).nth(allowed).is_none()
}

fn append_range(s: &mut String, first: usize, last: usize) {
    if !s.is_empty() { s.push(','); }
    write!(s, "{first}").unwrap();
    if first != last { write!(s, "-{last}").unwrap(); }
}

pub(super) fn scan(input: &Path, threshold: u8) -> Result<Plan, String> {
    let stamp = SourceStamp::read(input).map_err(|e| format!("无法读取源文件信息：{e}"))?;
    let plan = scan_pages(input, threshold, stamp);
    stamp.check(input)?;
    plan
}

fn scan_pages(input: &Path, threshold: u8, stamp: SourceStamp) -> Result<Plan, String> {
    let document = Document::open(input)?;
    let total = document.len();
    if total == 0 { return Err("PDF 中没有页面".into()); }
    let mut removed = Vec::new();
    let mut pages = String::new();
    let mut run_start = 1;
    for index in 0..total {
        // At zero every RGB value qualifies, so no bitmap is needed.
        let blank = threshold == 0 || is_blank(&document.render_at_dpi(index, 144)
            .map_err(|e| format!("无法检测第 {} 页：{e}", index + 1))?, threshold);
        if blank {
            let page = index + 1;
            removed.push(page);
            if run_start < page { append_range(&mut pages, run_start, index); }
            run_start = page + 1;
        }
    }
    if run_start <= total { append_range(&mut pages, run_start, total); }
    let kept = total - removed.len();
    Ok(Plan { removed, kept, total, selection: MergeInput { path: input.into(), pages }, stamp })
}

/// Load just the visible sheet; sheet zero contains the first candidates.
pub(super) fn thumbnails(plan: &Plan, sheet: usize, size: usize) -> Result<Vec<(i32, RgbImage)>, String> {
    if !matches!(size, 8 | 12) { return Err("每屏可显示 8 或 12 页".into()); }
    let input = &plan.selection.path;
    plan.stamp.check(input)?;
    let Some(pages) = plan.removed.chunks(size).nth(sheet) else { return Ok(Vec::new()); };
    let images = render_thumbnails(input, pages);
    plan.stamp.check(input)?;
    images
}

fn render_thumbnails(input: &Path, pages: &[usize]) -> Result<Vec<(i32, RgbImage)>, String> {
    let document = Document::open(input)?;
    pages.iter().map(|&page| {
        let index = page - 1;
        let (w, h) = document.size(index)?;
        let (w, h) = (f64::from(w), f64::from(h));
        let scale = (180. / w).min(140. / h);
        let pixels = |pt: f64| (pt * scale).round().max(1.) as u32;
        let number = i32::try_from(page).map_err(|_| "页码过大")?;
        Ok((number, document.render(index, pixels(w), pixels(h))?))
    }).collect()
}

pub(super) fn save(input: &Path, output: &Path, plan: &Plan) -> Result<Option<String>, String> {
    if plan.selection.path.as_path() != input { return Err("源文件与预览不一致，请重新预览。".into()); }
    plan.stamp.check(input)?;
    pdf::protect_output(output, [input])?;
    if plan.kept == 0 { return Ok(None); }

    // qpdf replaces its destination. Stage privately and publish without clobbering.
    let dir = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let staged = NamedTempFile::new_in(dir).map_err(|e| format!("无法在输出目录创建文件：{e}"))?.into_temp_path();
    let merged = pdf::merge(std::slice::from_ref(&plan.selection), &staged);
    plan.stamp.check(input)?;
    let warning = merged?;
    staged.persist_noclobber(output).map_err(|e| format!("无法另存为 {}（不会覆盖已有文件）：{}", output.display(), e.error))?;
    Ok(warning)
}
