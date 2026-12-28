//! Ordered page references, structural edits, and native image-to-page conversion.
use super::{
    MergeInput, page_ops, protect_output, raster_pdf::write_pages, render::Document, stage_merge,
    structure::Pdf,
};
use image::{RgbImage, imageops};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

pub(crate) mod images;
type Result<T> = std::result::Result<T, String>;

pub(crate) fn mix(
    inputs: &[MergeInput],
    output: &Path,
    reverse: &[bool],
    collate: bool,
) -> Result<(PathBuf, Option<String>)> {
    protect_output(output, inputs.iter().map(|p| p.path.as_path()))?;
    let mut prepared = inputs.to_vec();
    let layout = images::Layout {
        paper: Some([210., 297.]),
        dpi: 300,
        ..Default::default()
    };
    let _work = prepare_images(&mut prepared, &layout)?;
    let (temp, warning) = stage_merge(&prepared, output, collate, reverse)?;
    Ok((super::publish_numbered(temp, output)?, warning))
}

// qpdf expects file names. Hold the staging directory through completion of
// the single merge command. PDF-only jobs never allocate it.
fn prepare_images(
    files: &mut [MergeInput],
    layout: &images::Layout,
) -> Result<Option<tempfile::TempDir>> {
    let mut work = None;
    for (n, file) in files.iter_mut().enumerate() {
        if !is_picture(&file.path) {
            continue;
        }
        let dir = match &work {
            Some(dir) => dir,
            None => work.insert(tempfile::tempdir().map_err(|e| e.to_string())?),
        };
        let tmp = dir.path().join(format!("{n}.pdf"));
        write_pages(&tmp, 1, |_| images::render(&file.path, 0, layout, None))?;
        file.path = tmp;
    }
    Ok(work)
}

pub(crate) fn is_picture(path: &Path) -> bool {
    path.extension().is_some_and(|s| {
        ["png", "jpg", "jpeg"]
            .iter()
            .any(|ext| s.eq_ignore_ascii_case(ext))
    })
}

#[derive(Debug)]
pub(crate) struct Source {
    pub path: PathBuf,
    stamp: (u64, SystemTime),
}

fn signature(path: &Path) -> Result<(u64, SystemTime)> {
    let meta = path
        .metadata()
        .map_err(|e| format!("无法访问 {}：{e}", path.display()))?;
    Ok((meta.len(), meta.modified().map_err(|e| e.to_string())?))
}

#[derive(Debug, Clone)]
pub(crate) struct Page {
    pub src: Arc<Source>,
    pub index: usize,
    pub original: usize,
    pub marked: bool,
    pub rotation: i32,
    pub blank: bool,
}

impl Page {
    pub(crate) fn open(path: PathBuf, as_image: bool, base: usize) -> Result<Vec<Self>> {
        let stamp = signature(&path)?;
        let count = if as_image {
            1
        } else {
            page_ops::page_count(&path)?
        };
        let src = Arc::new(Source { path, stamp });
        Ok((0..count)
            .map(|index| Self {
                src: src.clone(),
                index,
                original: base + index,
                marked: false,
                rotation: 0,
                blank: false,
            })
            .collect())
    }
    pub(crate) fn check(&self) -> Result<()> {
        if signature(&self.src.path)? != self.src.stamp {
            return Err("源文件已更改，请重新选择文件。".into());
        }
        Ok(())
    }
}
/// Keep at most one open PDF while generating the current sheet. This object
/// only lives on the worker stack. Drafts retain page references, never a PDF.
#[derive(Default)]
pub(crate) struct Preview(Option<(Arc<Source>, Document)>);

impl Preview {
    pub(crate) fn render(
        &mut self,
        page: &Page,
        layout: &images::Layout,
        limit: u32,
    ) -> Result<RgbImage> {
        if is_picture(&page.src.path) {
            page.check()?;
            return Ok(images::render(&page.src.path, page.rotation, layout, Some(limit))?.0);
        }
        if self
            .0
            .as_ref()
            .is_none_or(|(last, _)| !Arc::ptr_eq(last, &page.src))
        {
            page.check()?;
            self.0 = None;
            self.0 = Some((page.src.clone(), Document::open(&page.src.path)?));
        }
        let (_, doc) = self.0.as_ref().ok_or("没有打开的文档")?;
        let (w, h) = doc.size(page.index)?;
        let scale = limit as f32 / w.max(h);
        let px = doc.render(
            page.index,
            (w * scale).round().max(1.) as u32,
            (h * scale).round().max(1.) as u32,
        )?;
        Ok(turn(px, page.rotation))
    }
}

fn turn(rgb: RgbImage, angle: i32) -> RgbImage {
    match angle.rem_euclid(360) {
        90 => imageops::rotate90(&rgb),
        180 => imageops::rotate180(&rgb),
        270 => imageops::rotate270(&rgb),
        _ => rgb,
    }
}

pub(crate) fn save_images(entries: &[Page], output: &Path, layout: &images::Layout) -> Result<()> {
    check_sources(entries, output)?;
    let folder = output.parent().unwrap_or_else(|| Path::new("."));
    let stage = tempfile::NamedTempFile::new_in(folder)
        .map_err(|e| e.to_string())?
        .into_temp_path();
    write_pages(&stage, entries.len(), |n| {
        let file = &entries[n];
        images::render(&file.src.path, file.rotation, layout, None)
            .map_err(|e| format!("第 {} 张图片（{}）：{e}", n + 1, file.src.path.display()))
    })?;
    stage
        .persist_noclobber(output)
        .map_err(|e| format!("无法保存图片 PDF：{}", e.error))
}

fn check_sources(entries: &[Page], output: &Path) -> Result<()> {
    if entries.is_empty() {
        return Err("没有可保存的页面".into());
    }
    page_ops::ensure_new(output, &entries[0].src.path)?;
    let mut seen = std::collections::HashSet::new();
    for item in entries {
        if seen.insert(Arc::as_ptr(&item.src)) {
            item.check()?
        }
    }
    Ok(())
}

pub(crate) fn reorder(entries: &[Page], output: &Path) -> Result<Option<String>> {
    check_sources(entries, output)?;
    let mut inputs: Vec<MergeInput> = vec![];
    for item in entries {
        if inputs.last().is_none_or(|f| f.path != item.src.path) {
            inputs.push(MergeInput {
                path: item.src.path.clone(),
                pages: String::new(),
            });
        }
        let row = inputs.last_mut().ok_or("没有可保存的页面")?;
        if !row.pages.is_empty() {
            row.pages.push(',')
        }
        row.pages.push_str(&(item.index + 1).to_string());
    }
    let _work = prepare_images(&mut inputs, &Default::default())?;
    let (temp, warning) = stage_merge(&inputs, output, false, &[])?;
    temp.persist_noclobber(output)
        .map_err(|e| format!("无法保存 {}：{}", output.display(), e.error))?;
    Ok(warning)
}

fn inherited<'a>(doc: &'a Pdf, mut page: &'a Value, key: &str) -> Result<Value> {
    for _ in 0..256 {
        if !page[key].is_null() || page["/Parent"].is_null() {
            return Ok(page[key].clone());
        }
        let parent = page["/Parent"].as_str().ok_or("PDF 页面父节点无效")?;
        page = doc.dict(parent);
    }
    Err("PDF 页面树过深或含循环引用".into())
}

fn visible_size(doc: &Pdf, page: &Value, angle: i32) -> Result<[f64; 2]> {
    let bounds = |key: &str| -> Result<[f64; 4]> {
        let b = doc.resolve(&page[key]);
        let mut v = [0.; 4];
        for (i, coord) in v.iter_mut().enumerate() {
            *coord = doc.resolve(&b[i]).as_f64().ok_or("页面边界无效")?
        }
        Ok([
            v[0].min(v[2]),
            v[1].min(v[3]),
            v[0].max(v[2]),
            v[1].max(v[3]),
        ])
    };
    let mut b = bounds("/MediaBox")?;
    if !page["/CropBox"].is_null() {
        let crop = bounds("/CropBox")?;
        for i in 0..2 {
            b[i] = b[i].max(crop[i]);
            b[i + 2] = b[i + 2].min(crop[i + 2])
        }
    }
    let u = doc.resolve(&page["/UserUnit"]).as_f64().unwrap_or(1.);
    let mut size = [(b[2] - b[0]) * u, (b[3] - b[1]) * u];
    if !size.iter().all(|v| v.is_finite() && *v > 0.) {
        return Err("页面尺寸无效".into());
    }
    if angle.rem_euclid(180) != 0 {
        size.swap(0, 1)
    }
    Ok(size)
}

// Keep indirect page identities intact. Existing outline destinations and links
// consequently keep targeting the same page even after insertions.
pub(crate) fn edit(entries: &[Page], output: &Path, blank_mm: Option<[f64; 2]>) -> Result<()> {
    check_sources(entries, output)?;
    let mut doc = Pdf::edit(&entries[0].src.path)?;
    let (_, catalog) = doc.catalog()?;
    let root = catalog["/Pages"].as_str().ok_or("PDF 页面树缺失")?;
    let mut pages = doc.dict(root).clone();
    if !pages.is_object() {
        return Err("文档根页面树无效。".into());
    }
    let mut kids = Vec::with_capacity(entries.len());
    let inserting = entries.iter().any(|item| item.blank);
    let mut originals = 0;
    for item in entries {
        let id = doc.data["pages"][item.index]["object"]
            .as_str()
            .ok_or("原始页面编号无效")?
            .to_string();
        let mut page = doc.dict(&id).clone();
        if !page.is_object() {
            return Err("无效的页面对象".into());
        }
        let angle = doc
            .resolve(&inherited(&doc, &page, "/Rotate")?)
            .as_f64()
            .unwrap_or(0.);
        if angle % 90. != 0. {
            return Err("无法处理非直角的页面旋转属性。".into());
        }
        let angle = angle.rem_euclid(360.) as i32;
        if inserting {
            for key in ["/Resources", "/MediaBox", "/CropBox", "/Rotate"] {
                if page[key].is_null() {
                    let prop = inherited(&doc, &page, key)?;
                    if !prop.is_null() {
                        page[key] = prop
                    }
                }
            }
            page["/Parent"] = json!(root);
        }
        if item.blank {
            let [w, h] = match blank_mm {
                Some(v) => v.map(|m| m * 72. / 25.4),
                None => visible_size(&doc, &page, angle)?,
            };
            let new_id = doc.alloc();
            doc.set(&new_id,json!({"/Type":"/Page","/Parent":root,"/MediaBox":[0,0,w,h],"/CropBox":[0,0,w,h],"/Resources":{},"/Rotate":0}));
            kids.push(new_id);
        } else {
            if originals != item.index {
                return Err("原文件页序已变化，请重新选择文件。".into());
            }
            originals += 1;
            if item.rotation != 0 {
                page["/Rotate"] = json!((angle + item.rotation).rem_euclid(360))
            }
            if inserting || item.rotation != 0 {
                doc.set(&id, page)
            }
            kids.push(id);
        }
    }
    if originals != doc.len() {
        return Err("页数已更改，请重新选择文件。".into());
    }
    if inserting {
        pages["/Kids"] = json!(kids);
        pages["/Count"] = json!(entries.len());
        doc.set(root, pages);
    }
    doc.write(output)
}
