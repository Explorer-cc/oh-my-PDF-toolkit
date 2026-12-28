use std::path::Path;

use image::{Rgb, RgbImage};

use crate::pdf::{
    self,
    render::Document,
    structure::sheets::{self, Tile},
};

const A4_PT: (f64, f64) = (210.0 * 72.0 / 25.4, 297.0 * 72.0 / 25.4);
const MAX_PIXELS: u64 = 32_000_000;
const MAX_EDGE: u32 = 16_384;

#[derive(Clone, Copy)]
pub(super) enum Resolution {
    Preview { width: f64, height: f64 },
    Output,
}

pub(super) struct Settings {
    pub gap_mm: f64,
    pub cols: usize,
    pub rows: usize,
    pub fixed_a4: bool,
    pub pages: String,
}

struct Page {
    id: usize,
    width: f64,
    height: f64,
}

struct Sheet {
    pages: Vec<Page>,
    width: f64,
    height: f64,
}

pub(super) struct Book {
    pages: Vec<usize>,
    settings: Settings,
}

impl Book {
    pub fn new(doc: &Document, settings: Settings) -> Result<Self, String> {
        if !(1..=12).contains(&settings.cols) || !(1..=12).contains(&settings.rows) {
            return Err("行数和列数须在 1 至 12 之间。".into());
        }
        if !(0.0..=200.0).contains(&settings.gap_mm) {
            return Err("页间距必须在 0 到 200 毫米之间。".into());
        }
        let pages = pdf::pages(&settings.pages, doc.len())?;
        if pages.is_empty() {
            return Err("没有可拼版的页面。".into());
        }
        Ok(Self { pages, settings })
    }

    pub fn count(&self) -> usize {
        self.pages
            .len()
            .div_ceil(self.settings.cols * self.settings.rows)
    }

    // Read dimensions only for this sheet. The renderer reports the displayed size
    // after page rotation; the same coordinate system is used for the pixels.
    fn sheet(&self, doc: &Document, index: usize) -> Result<Sheet, String> {
        let s = &self.settings;
        let ids = self
            .pages
            .chunks(s.cols * s.rows)
            .nth(index)
            .ok_or("该张拼版不存在。")?;
        let mut pages = Vec::with_capacity(ids.len());
        let mut cell = (0.0_f64, 0.0_f64);
        for &id in ids {
            let (w, h) = doc.size(id)?;
            if !(w.is_finite() && w > 0.0 && h.is_finite() && h > 0.0) {
                return Err(format!("第 {} 页尺寸无效。", id + 1));
            }
            let (width, height) = (f64::from(w), f64::from(h));
            cell = (cell.0.max(width), cell.1.max(height));
            pages.push(Page { id, width, height });
        }
        let gap = s.gap_mm * 72.0 / 25.4;
        let gx = (s.cols - 1) as f64 * gap;
        let gy = (s.rows - 1) as f64 * gap;
        let (width, height) = if s.fixed_a4 {
            A4_PT
        } else {
            (cell.0 * s.cols as f64 + gx, cell.1 * s.rows as f64 + gy)
        };
        if width <= gx || height <= gy {
            return Err("页间距过大，请减小间距或行列数。".into());
        }
        Ok(Sheet {
            pages,
            width,
            height,
        })
    }

    pub fn render(
        &self,
        doc: &Document,
        index: usize,
        resolution: Resolution,
    ) -> Result<(RgbImage, f32, f32), String> {
        let sheet = self.sheet(doc, index)?;
        let s = &self.settings;
        let scale = match resolution {
            Resolution::Preview { width, height } => (width.clamp(1.0, 1600.0) / sheet.width)
                .min(height.clamp(1.0, 1600.0) / sheet.height),
            Resolution::Output if s.fixed_a4 => 300.0 / 72.0,
            Resolution::Output => 144.0 / 72.0,
        };
        let width = (sheet.width * scale).round().max(1.0);
        let height = (sheet.height * scale).round().max(1.0);
        if width > f64::from(MAX_EDGE)
            || height > f64::from(MAX_EDGE)
            || width * height > MAX_PIXELS as f64
        {
            return Err(format!(
                "整图尺寸过大（{width:.0} × {height:.0} 像素）。请减少行列数，或改用固定 A4 纸张。"
            ));
        }
        let (width, height) = (width as u32, height as u32);
        if !s.fixed_a4 && s.cols == 1 && s.rows == 1 {
            let image = doc.render(sheet.pages[0].id, width, height)?;
            return Ok((image, sheet.width as f32, sheet.height as f32));
        }
        let mut image = RgbImage::from_pixel(width, height, Rgb([255; 3]));
        for tile in self.tiles(&sheet) {
            let (left, top, w, h) = (
                tile.x,
                sheet.height - tile.y - tile.height,
                tile.width,
                tile.height,
            );
            // Round edges rather than widths, so adjacent pages share a boundary.
            let x = (left * scale).round() as u32;
            let y = (top * scale).round() as u32;
            let right = (((left + w) * scale).round() as u32).min(width);
            let bottom = (((top + h) * scale).round() as u32).min(height);
            if right <= x || bottom <= y {
                // A tiny preview may not resolve this page. Never silently omit it in an export.
                if let Resolution::Output = resolution {
                    return Err(format!(
                        "第 {} 页在拼版中不足一像素，请调整网格或画布尺寸。",
                        tile.index + 1
                    ));
                }
                continue;
            }
            let tile = doc.render(tile.index, right - x, bottom - y)?;
            let row_len = tile.width() as usize * 3;
            let left = x as usize * 3;
            let rows = image.chunks_exact_mut(width as usize * 3).skip(y as usize);
            for (dst, src) in rows.zip(tile.chunks_exact(row_len)) {
                dst[left..left + row_len].copy_from_slice(src);
            }
        }
        Ok((image, sheet.width as f32, sheet.height as f32))
    }

    fn tiles(&self, sheet: &Sheet) -> Vec<Tile> {
        let s = &self.settings;
        let gap = s.gap_mm * 72.0 / 25.4;
        let mut tiles = Vec::with_capacity(sheet.pages.len());
        let cell_w = (sheet.width - (s.cols - 1) as f64 * gap) / s.cols as f64;
        let cell_h = (sheet.height - (s.rows - 1) as f64 * gap) / s.rows as f64;
        for (n, page) in sheet.pages.iter().enumerate() {
            let fit = if s.fixed_a4 {
                (cell_w / page.width).min(cell_h / page.height)
            } else {
                1.0
            };
            let w = page.width * fit;
            let h = page.height * fit;
            let left = (n % s.cols) as f64 * (cell_w + gap) + (cell_w - w) / 2.0;
            let top = (n / s.cols) as f64 * (cell_h + gap) + (cell_h - h) / 2.0;
            tiles.push(Tile {
                index: page.id,
                x: left,
                y: sheet.height - top - h,
                width: w,
                height: h,
            });
        }
        tiles
    }

    pub fn save(
        &self,
        doc: &Document,
        source: &Path,
        stamp: pdf::SourceStamp,
        output: &Path,
    ) -> Result<(), String> {
        let mut plan = Vec::with_capacity(self.count());
        for i in 0..self.count() {
            let sheet = self.sheet(doc, i)?;
            if sheet.width.max(sheet.height) > 14400.0 {
                return Err("拼版纸张过大，请减少行列或选择 A4。".into());
            }
            plan.push(sheets::Sheet {
                width: sheet.width,
                height: sheet.height,
                tiles: self.tiles(&sheet),
            });
        }
        sheets::save(source, stamp, output, &plan)
    }
}
