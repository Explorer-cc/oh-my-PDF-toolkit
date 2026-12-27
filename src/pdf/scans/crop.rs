use super::{Region, Settings};
use crate::pdf::{
    qpdf_command, source_snapshot,
    width::{self, Objects, object, stream},
};
use image::{Rgb, RgbImage, imageops};
use serde_json::{Map, Value, json};
use std::{fs::File, path::Path};

const PT: f32 = 72. / 25.4;

/// Explicit margins are measured in tenths of a millimetre. Rendering
/// resolution is deliberately absent from the geometry used for export.
#[derive(Clone, Copy)]
pub(super) struct Layout {
    rect: Region,
    out: [f32; 2],
    scale: f32,
    content: [f32; 2],
}

impl Layout {
    pub fn plan(
        settings: &Settings,
        size: (f32, f32),
        sample: &RgbImage,
        index: usize,
    ) -> Result<Self, String> {
        let (w, h) = size;
        let rect = if let Some(region) = settings.crop_boxes.get(&index) {
            *region
        } else if settings.enabled("manual") {
            let v = |id| settings.get(id) as f32 * PT / 10.;
            Region::new([
                v("left") / w,
                v("top") / h,
                1. - v("right") / w,
                1. - v("bottom") / h,
            ])?
        } else {
            let cut = settings.get("threshold") as u8;
            let (width, height) = sample.dimensions();
            let [mut x1, mut y1, mut x2, mut y2] = [width, height, 0, 0];
            for (x, y, p) in sample.enumerate_pixels() {
                if p.0.iter().any(|&c| c < cut) {
                    x1 = x1.min(x);
                    y1 = y1.min(y);
                    x2 = x2.max(x + 1);
                    y2 = y2.max(y + 1);
                }
            }
            if x1 >= x2 || y1 >= y2 {
                Region([0., 0., 1., 1.])
            } else {
                Region([
                    x1.saturating_sub(1) as f32 / width as f32,
                    y1.saturating_sub(1) as f32 / height as f32,
                    (x2 + 1).min(width) as f32 / width as f32,
                    (y2 + 1).min(height) as f32 / height as f32,
                ])
            }
        };
        let [a, b, c, d] = rect.0;
        let (cw, ch) = (w * (c - a), h * (d - b));
        if cw < 0.1 || ch < 0.1 {
            return Err("裁剪范围太小，请检查内缩量。".into());
        }
        let out = match settings.get("fit") {
            1 => {
                let m = settings.get("margin") as f32 * PT;
                [cw + 2. * m, ch + 2. * m]
            }
            2 => [w, h],
            3 => [210. * PT, 297. * PT],
            4 => [297. * PT, 210. * PT],
            _ => [cw, ch],
        };
        let scale = if settings.get("fit") >= 3 {
            (out[0] / cw).min(out[1] / ch)
        } else {
            1.
        };
        Ok(Self {
            rect,
            out,
            scale,
            content: [cw * scale, ch * scale],
        })
    }

    pub fn hint(self, w: f32, h: f32) -> String {
        let [a, b, c, d] = self.rect.0;
        format!(
            "四边内缩（毫米） 左 {:.1}  上 {:.1}  右 {:.1}  下 {:.1}。输出 {:.1} × {:.1} 毫米。",
            w * a / PT,
            h * b / PT,
            w * (1. - c) / PT,
            h * (1. - d) / PT,
            self.out[0] / PT,
            self.out[1] / PT
        )
    }

    pub fn render(
        self,
        mut image: RgbImage,
        overlay: bool,
        dpi: Option<u32>,
    ) -> Result<(RgbImage, f32, f32), String> {
        let [x, y, r, b] = self.rect.pixels(image.width(), image.height());
        if overlay {
            for (u, v, p) in image.enumerate_pixels_mut() {
                if u < x || v < y || u >= r || v >= b {
                    p.0 = p.0.map(|c| (c as u16 * 2 / 3) as u8)
                } else if u == x || v == y || u + 1 == r || v + 1 == b {
                    *p = Rgb([14, 149, 119])
                }
            }
            return Ok((image, self.out[0], self.out[1]));
        }
        let pp = dpi.map_or_else(
            || (1100. / self.out[0]).min(1200. / self.out[1]),
            |d| d as f32 / 72.,
        );
        let [ow, oh] = self.out.map(|v| (v * pp).round().max(1.) as u32);
        if ow.max(oh) > 32768 || u64::from(ow) * u64::from(oh) > 74_000_000 {
            return Err("裁剪后图像太大，请降低输出 DPI。".into());
        }
        let crop = imageops::crop_imm(&image, x, y, r - x, b - y);
        let [w, h] = self.content.map(|n| (n * pp).round().max(1.) as u32);
        let mut output = RgbImage::from_pixel(ow, oh, Rgb([255; 3]));
        let content = imageops::resize(&*crop, w, h, imageops::FilterType::Triangle);
        imageops::replace(
            &mut output,
            &content,
            i64::from(ow.saturating_sub(w) / 2),
            i64::from(oh.saturating_sub(h) / 2),
        );
        Ok((output, self.out[0], self.out[1]))
    }
}

fn unrotate(point: [f32; 2], turns: i64) -> [f64; 2] {
    let [u, v] = point.map(f64::from);
    match turns.rem_euclid(4) {
        1 => [v, u],
        2 => [1. - u, v],
        3 => [1. - v, 1. - u],
        _ => [u, 1. - v],
    }
}

/// For a tight crop change only CropBox. For paper/margin modes, clip
/// before scaling so formerly hidden content cannot bleed into the padding.
pub(super) fn vector(
    source: &Path,
    file: File,
    layouts: &[Layout],
) -> Result<Option<String>, String> {
    let temp = source_snapshot(source)?;
    let info = width::read_pdf(qpdf_command()?.current_dir(temp.path()).arg("source.pdf"))?;
    let header = &info["qpdf"][0];
    let objs = Objects(&info["qpdf"][1]);
    let mut changes = Map::new();
    let mut id = header["maxobjectid"]
        .as_u64()
        .ok_or("无法新增页面内容对象")?;
    let pages = width::pages(&info)?;
    if layouts.len() != pages.len() {
        return Err("预览与文件页数不符。".into());
    }
    for (entry, layout) in pages.iter().zip(layouts) {
        let page = objs.resolve(&entry["object"]);
        let mut updated = page.clone();
        let (area, axis) = objs.geometry(page)?;
        let angle = objs.inherited(page, "/Rotate")?.as_f64().unwrap_or(0.) as i64;
        let [a, b, c, d] = layout.rect.0;
        let p = unrotate([a, b], angle / 90);
        let q = unrotate([c, d], angle / 90);
        let mut rect = [0.; 4];
        for i in 0..2 {
            let extent = area[i + 2] - area[i];
            rect[i] = area[i] + p[i].min(q[i]) * extent;
            rect[i + 2] = area[i] + p[i].max(q[i]) * extent;
        }
        let unit = objs.unit(page)?;
        let scale = f64::from(layout.scale);
        let mut paper = layout.out.map(|v| f64::from(v) / unit);
        if axis == 1 {
            paper.swap(0, 1)
        }
        let [x, y, r, b] = rect;
        let (w, h) = (r - x, b - y);
        updated["/CropBox"] = json!(rect);
        if (w - paper[0]).abs() > 0.001 || (h - paper[1]).abs() > 0.001 {
            let cx = (x + r) * scale / 2.;
            let cy = (y + b) * scale / 2.;
            let bounds = json!([
                cx - paper[0] / 2.,
                cy - paper[1] / 2.,
                cx + paper[0] / 2.,
                cy + paper[1] / 2.
            ]);
            for key in ["/MediaBox", "/CropBox", "/BleedBox", "/TrimBox", "/ArtBox"] {
                if matches!(key, "/MediaBox" | "/CropBox") || !page[key].is_null() {
                    updated[key] = bounds.clone()
                }
            }
            if let Some(contents) = entry["contents"].as_array().filter(|c| !c.is_empty()) {
                let mut list = vec![];
                id += 1;
                changes.insert(
                    format!("obj:{id} 0 R"),
                    stream(&format!(
                        "q\n{scale} 0 0 {scale} 0 0 cm\n{x} {y} {w} {h} re W n\n"
                    )),
                );
                list.push(Value::String(format!("{id} 0 R")));
                list.extend(contents.iter().cloned());
                id += 1;
                changes.insert(format!("obj:{id} 0 R"), stream("\nQ\n"));
                list.push(Value::String(format!("{id} 0 R")));
                updated["/Contents"] = Value::Array(list);
            }
            objs.annotations(page, &mut updated, scale, &mut changes)?;
        }
        let key = entry["object"].as_str().ok_or("页面对象丢失")?;
        changes.insert(format!("obj:{key}"), object(updated));
    }
    width::rewrite(temp.path(), json!({"qpdf":[header,changes]}), file)
}
