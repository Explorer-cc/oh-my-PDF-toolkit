//! Page-oriented document processing. Only redacted pixels go into a new
//! document. Never copy the source outline tree, forms or Info into it.
use super::{page_ops, raster_pdf, render::Document};
use image::{Rgb, RgbImage};
use std::{collections::BTreeMap, path::Path};
use tempfile::NamedTempFile;

mod crop;
mod filters;
pub(crate) use filters::mean;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Deskew,
    Crop,
    Enhance,
    Simulate,
    Redact,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Region(pub [f32; 4]);
impl Region {
    pub fn new(rect: [f32; 4]) -> Result<Self, String> {
        if rect.iter().all(|n| (0.0..=1.0).contains(n)) && rect[0] < rect[2] && rect[1] < rect[3] {
            Ok(Self(rect))
        } else {
            Err("区域无效。请检查四边内缩距离或重新拖框。".into())
        }
    }
    fn pixels(self, w: u32, h: u32) -> [u32; 4] {
        let [u, v, r, b] = self.0;
        let x = ((u * w as f32).floor() as u32).min(w - 1);
        let y = ((v * h as f32).floor() as u32).min(h - 1);
        [
            x,
            y,
            ((r * w as f32).ceil() as u32).clamp(x + 1, w),
            ((b * h as f32).ceil() as u32).clamp(y + 1, h),
        ]
    }
}

#[derive(Clone)]
pub(crate) struct Settings {
    pub kind: Kind,
    pub values: BTreeMap<&'static str, i32>,
    pub crop_boxes: BTreeMap<usize, Region>,
    pub masks: BTreeMap<usize, Vec<Region>>,
    pub overlay: bool,
}
impl Settings {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            values: BTreeMap::new(),
            crop_boxes: BTreeMap::new(),
            masks: BTreeMap::new(),
            overlay: true,
        }
    }
    pub fn get(&self, key: &str) -> i32 {
        self.values.get(key).copied().unwrap_or_default()
    }
    pub fn enabled(&self, key: &str) -> bool {
        self.get(key) != 0
    }

    fn masks(&self, i: usize) -> &[Region] {
        self.masks.get(&i).map_or(&[], Vec::as_slice)
    }
    fn dpi(&self) -> u32 {
        self.get("dpi").clamp(36, 600) as u32
    }
}

const PREVIEW_EDGE: f32 = 920.;

fn scaled(doc: &Document, i: usize, limit: f32) -> Result<RgbImage, String> {
    let (w, h) = doc.size(i)?;
    let scale = limit / w.max(h);
    doc.render(
        i,
        (w * scale).round().max(1.) as u32,
        (h * scale).round().max(1.) as u32,
    )
}

fn layout(doc: &Document, i: usize, s: &Settings) -> Result<crop::Layout, String> {
    let sample = scaled(doc, i, 1500.)?;
    crop::Layout::plan(s, doc.size(i)?, &sample, i)
}

struct Product {
    image: RgbImage,
    size: (f32, f32),
    hint: String,
}

fn process(doc: &Document, index: usize, s: &Settings, preview: bool) -> Result<Product, String> {
    let size = doc.size(index)?;
    let mut image = if preview {
        scaled(doc, index, PREVIEW_EDGE)?
    } else {
        doc.render_large(index, s.dpi())?
    };
    let hint = match s.kind {
        Kind::Deskew => {
            let angle = if s.enabled("auto") {
                filters::correction(&scaled(doc, index, 850.)?)
            } else {
                Some(s.get("angle") as f32 / 10.)
            };
            let (out, hint) = filters::deskew(image, angle, s);
            image = out;
            hint
        }
        Kind::Enhance => {
            image = filters::enhance(image, s);
            "可同时应用多种滤镜，漂白强度过高可能损失浅色笔迹。".into()
        }
        Kind::Simulate => {
            let (out, hint) = filters::simulate(image, index, s);
            image = out;
            hint
        }
        Kind::Redact => {
            let masks = s.masks(index);
            let fill = Rgb(["r", "g", "b"].map(|k| s.get(k).clamp(0, 255) as u8));
            let factor = PREVIEW_EDGE / size.0.max(size.1);
            let (w, h) = (
                (size.0 * factor).round().max(1.) as u32,
                (size.1 * factor).round().max(1.) as u32,
            );
            for &area in masks {
                // If preview rounding covers any part of a boundary pixel,
                // include that whole pixel's footprint in the final mask.
                let covered = if preview {
                    area
                } else {
                    let [x, y, r, b] = area.pixels(w, h);
                    Region([
                        x as f32 / w as f32,
                        y as f32 / h as f32,
                        r as f32 / w as f32,
                        b as f32 / h as f32,
                    ])
                };
                filters::mask(&mut image, covered, fill)
            }
            let total: usize = s.masks.values().map(Vec::len).sum();
            format!(
                "本页 {} 个遮挡框，全文共 {total} 个。请逐页确认遮挡范围。",
                masks.len()
            )
        }
        Kind::Crop => {
            let layout = layout(doc, index, s)?;
            let hint = layout.hint(size.0, size.1);
            let (out, w, h) =
                layout.render(image, preview && s.overlay, (!preview).then(|| s.dpi()))?;
            return Ok(Product {
                image: out,
                size: (w, h),
                hint,
            });
        }
    };
    Ok(Product { image, size, hint })
}

pub(crate) fn preview(
    source: &Path,
    index: usize,
    s: &Settings,
) -> Result<(RgbImage, usize, String), String> {
    let doc = Document::open(source)?;
    let page = process(&doc, index, s, true)?;
    Ok((page.image, doc.len(), page.hint))
}

/// Copy uncertain pages structurally, including selectable text and vector
/// paths. Only pages with a reliable, non-zero tilt need a bitmap rewrite.
fn auto_deskew(
    doc: &Document,
    source: &Path,
    staged: &Path,
    s: &Settings,
) -> Result<Option<String>, String> {
    let mut changed = vec![];
    for index in 0..doc.len() {
        if let Some(angle) = filters::correction(&scaled(doc, index, 850.)?) {
            changed.push((index, angle));
        }
    }
    if changed.is_empty() {
        std::fs::copy(source, staged).map_err(|e| e.to_string())?;
        return Ok(Some("未检测到需要校正的页面，已保留原文档。".into()));
    }
    let corrected = tempfile::NamedTempFile::new()
        .map_err(|e| e.to_string())?
        .into_temp_path();
    raster_pdf::write_pages(&corrected, changed.len(), |n| {
        let (index, angle) = changed[n];
        let (w, h) = doc.size(index)?;
        let image = doc.render_large(index, s.dpi())?;
        Ok((filters::deskew(image, Some(angle), s).0, w, h))
    })?;
    let mut plan = Vec::<super::MergeInput>::new();
    let mut n = 0;
    for index in 0..doc.len() {
        let (path, num) = if changed.get(n).is_some_and(|(i, _)| *i == index) {
            n += 1;
            (&*corrected, n)
        } else {
            (source, index + 1)
        };
        if plan.last().is_none_or(|input| input.path != path) {
            plan.push(super::MergeInput {
                path: path.to_path_buf(),
                pages: String::new(),
            });
        }
        let input = plan.last_mut().ok_or("没有可处理的页面")?;
        if !input.pages.is_empty() {
            input.pages.push(',')
        }
        input.pages.push_str(&num.to_string());
    }
    let warning = super::merge(&plan, staged)?.unwrap_or_default();
    Ok(Some(format!("自动校正 {n} 页，保留其余页面。{warning}")))
}

pub(crate) fn save(source: &Path, output: &Path, s: &Settings) -> Result<String, String> {
    page_ops::ensure_new(output, source)?;
    let doc = Document::open(source)?;
    if s.kind == Kind::Redact && s.masks.values().all(Vec::is_empty) {
        return Err("请至少框选一个要遮挡的区域。".into());
    }
    let dir = output.parent().unwrap_or(Path::new("."));
    let staged = NamedTempFile::new_in(dir)
        .map_err(|e| e.to_string())?
        .into_temp_path();
    let warning = if s.kind == Kind::Crop && !s.enabled("raster") {
        let layouts = (0..doc.len())
            .map(|i| layout(&doc, i, s))
            .collect::<Result<Vec<_>, _>>()?;
        crop::vector(
            source,
            std::fs::File::create(&staged).map_err(|e| e.to_string())?,
            &layouts,
        )?
    } else if s.kind == Kind::Deskew && s.enabled("auto") {
        auto_deskew(&doc, source, &staged, s)?
    } else {
        raster_pdf::write_pages(&staged, doc.len(), |i| {
            let product =
                process(&doc, i, s, false).map_err(|e| format!("第 {} 页：{e}", i + 1))?;
            Ok((product.image, product.size.0, product.size.1))
        })?;
        None
    };
    let count = doc.len();
    drop(doc);
    if page_ops::page_count(&staged)? != count {
        return Err("输出文件页数不匹配，未另存。".into());
    }
    staged
        .persist_noclobber(output)
        .map_err(|e| format!("未保存，请另选文件名：{}", e.error))?;
    Ok(format!(
        "已保存 {count} 页至 {}。{}",
        output.display(),
        warning.unwrap_or_default()
    ))
}

pub(crate) fn snapshot(path: &Path) -> Result<tempfile::TempDir, String> {
    let source = super::source_snapshot(path)?;
    let probe = super::qpdf_command()?
        .current_dir(source.path())
        .args(["--is-encrypted", "source.pdf"])
        .output()
        .map_err(|e| e.to_string())?;
    match probe.status.code() {
        Some(0) => Err("PDF 已加密，请先用已知密码解密。".to_string()),
        Some(2) => Ok(source),
        _ => Err("无法确认文件的加密状态。".to_string()),
    }
}

/// Resolve each input separately so damage or encryption does not cancel
/// conversion of the remaining documents.
pub(crate) fn deskew_batch(
    paths: &[std::path::PathBuf],
    destination: &Path,
    mut options: Settings,
) -> (bool, String) {
    use std::fmt::Write;
    let mut details = String::new();
    let mut saved = 0;
    options.kind = Kind::Deskew;
    options.values.insert("auto", 1);
    for path in paths {
        let result = (|| {
            let source = snapshot(path)?;
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let mut output = destination.join(format!("{stem}_校正.pdf"));
            let mut seq = 2;
            while output.try_exists().map_err(|e| e.to_string())? {
                output = destination.join(format!("{stem}_校正 ({seq}).pdf"));
                seq += 1;
            }
            save(&source.path().join("source.pdf"), &output, &options)
        })();
        match result {
            Ok(msg) => {
                saved += 1;
                let _ = writeln!(details, "{msg}");
            }
            Err(error) => {
                let _ = writeln!(details, "{} 失败：{error}", path.display());
            }
        }
    }
    (
        saved != paths.len(),
        format!("已自动校正 {saved} 份，共 {} 份。\n{details}", paths.len()),
    )
}

#[cfg(test)]
mod tests;
