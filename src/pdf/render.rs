use std::{path::Path, sync::LazyLock};

use image::RgbImage;
use pdfium_render::prelude::*;

/// Only render jobs touch this binding; selecting a card never loads a library.
static ENGINE: LazyLock<Result<Pdfium, String>> = LazyLock::new(|| {
    let name = Pdfium::pdfium_platform_library_name();
    let path = super::engine_dir("renderer")?.join(name);
    Pdfium::bind_to_library(&path).map(Pdfium::new)
        .map_err(|e| format!("无法加载 PDF 渲染库 {}：{e}", path.display()))
});

pub(crate) struct Document(PdfDocument<'static>);

// Use the same rounding as the encoder, including at the last valid DPI.
pub(crate) fn max_dpi(fits: impl Fn(u32) -> bool) -> u32 {
    let (mut lo, mut hi) = (0, 1201);
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

fn dimensions((w, h): (f32, f32), dpi: u32) -> (u32, u32) {
    let px = |pt: f32| (f64::from(pt) * f64::from(dpi) / 72.).round().max(1.) as u32;
    (px(w), px(h))
}

fn fits_large((w, h): (u32, u32)) -> bool {
    w.max(h) <= 32_768 && u64::from(w) * u64::from(h) <= 74_000_000
}

impl Document {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        let doc = ENGINE.as_ref().map_err(Clone::clone)?.load_pdf_from_file(path, None)
            .map_err(|e| format!("无法打开 {}：{e}", path.display()))?;
        if doc.pages().is_empty() { return Err("PDF 没有可处理的页面".into()); }
        Ok(Self(doc))
    }

    pub(crate) fn len(&self) -> usize { self.0.pages().len() as usize }

    pub(crate) fn page(&self, index: usize) -> Result<PdfPage<'_>, String> {
        let n = i32::try_from(index).map_err(|_| "页码过大")?;
        self.0.pages().get(n).map_err(|e| format!("无法读取第 {} 页：{e}", index + 1))
    }

    /// Render only one band of the full-size page. The native renderer still
    /// draws forms and annotations with the same coordinates as a full render.
    pub(crate) fn strip(&self, index: usize, width: u32, height: u32, y: u32, rows: u32) -> Result<RgbImage, String> {
        if width == 0 || rows == 0 || width.max(height) > 32_768 ||
            y.saturating_add(rows) > height || u64::from(width) * u64::from(rows) > 24_000_000 {
            return Err("分带尺寸超出范围，请降低 DPI".into());
        }
        let page = self.page(index)?;
        let mut bitmap = PdfBitmap::empty(width as i32, rows as i32, PdfBitmapFormat::BGR)
            .map_err(|e| format!("无法创建分带：{e}"))?;
        let config = PdfRenderConfig::new().set_fixed_size(width as i32, height as i32)
            .set_format(PdfBitmapFormat::BGR).set_reverse_byte_order(true).set_origin(0, -(y as i32));
        page.render_into_bitmap_with_config(&mut bitmap, &config).map_err(|e| format!("无法渲染分带：{e}"))?;
        Self::rgb(bitmap, width, rows)
    }

    pub(crate) fn size(&self, index: usize) -> Result<(f32, f32), String> {
        let n = i32::try_from(index).map_err(|_| "页码过大")?;
        let rect = self.0.pages().page_size(n).map_err(|e| format!("无法读取第 {} 页的尺寸：{e}", index + 1))?;
        let (w, h) = (rect.width().value, rect.height().value);
        if !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. { return Err(format!("第 {} 页的尺寸无效", index + 1)); }
        Ok((w, h))
    }

    pub(crate) fn render_at_dpi(&self, index: usize, dpi: u32) -> Result<RgbImage, String> {
        if dpi == 0 { return Err("分辨率须大于零".into()); }
        let (w, h) = dimensions(self.size(index)?, dpi);
        self.render(index, w, h)
    }

    pub(crate) fn large_dpi_limit(&self) -> Result<u32, String> {
        let mut limit = 1200;
        for i in 0..self.len() {
            let size = self.size(i)?;
            if !fits_large(dimensions(size, limit)) {
                limit = max_dpi(|dpi| fits_large(dimensions(size, dpi)));
            }
        }
        Ok(limit)
    }

    /// Allocate at most one output image for transformations that require the
    /// complete page. Limit the transient PDFium bitmap to a single strip.
    pub(crate) fn render_large(&self,index:usize,dpi:u32)->Result<RgbImage,String>{
        let (w,h) = dimensions(self.size(index)?, dpi);
        let pixels=u64::from(w)*u64::from(h);
        if dpi == 0 || !fits_large((w, h)) {
            return Err(format!("第 {} 页过大，请降低 DPI",index+1))
        }
        if pixels<=8_000_000 && w.max(h)<=16384 {return self.render(index,w,h)}
        let mut bytes=Vec::new();
        bytes.try_reserve_exact(pixels as usize*3).map_err(|_|"内存不足，请降低 DPI")?;
        for y in (0..h).step_by(256) {
            bytes.extend_from_slice(self.strip(index,w,h,y,(h-y).min(256))?.as_raw());
        }
        RgbImage::from_raw(w,h,bytes).ok_or_else(||"读取页面像素失败".into())
    }

    pub(crate) fn render(&self, index: usize, width: u32, height: u32) -> Result<RgbImage, String> {
        if width == 0 || height == 0 || width.max(height) > 16384 || u64::from(width) * u64::from(height) > 24_000_000 {
            return Err(format!("渲染尺寸 {width} × {height} 超出范围；请降低分辨率"));
        }
        let page = self.page(index)?;
        // White background, form fields and annotations are PdfRenderConfig defaults.
        let config = PdfRenderConfig::new().set_fixed_size(width as i32, height as i32)
            .set_format(PdfBitmapFormat::BGR).set_reverse_byte_order(true);
        let bitmap = page.render_with_config(&config).map_err(|e| format!("无法渲染第 {} 页：{e}", index + 1))?;
        Self::rgb(bitmap, width, height)
    }

    fn rgb(bitmap: PdfBitmap<'_>, width:u32, height:u32) -> Result<RgbImage, String> {
        let mut bytes = bitmap.as_raw_bytes();
        let row = width as usize * 3;
        let stride = bytes.len() / height as usize;
        if stride < row { return Err("渲染库返回了不完整的图像".into()); }
        if row != stride {
            for y in 1..height as usize { bytes.copy_within(y * stride..y * stride + row, y * row); }
            bytes.truncate(row * height as usize);
        }
        RgbImage::from_raw(width, height, bytes).ok_or_else(|| "无法读取页面像素".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn rotated_narrow_page_preserves_visible_size_colors_and_row_alignment() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("input.pdf");
        let rotated = dir.path().join("rotated.pdf");
        super::super::raster_pdf::write_pages(&original, 1, |_| {
            let bitmap = RgbImage::from_fn(24, 12, |x, _| {
                if x < 12 { Rgb([255, 0, 0]) } else { Rgb([0, 0, 255]) }
            });
            Ok((bitmap, 24., 12.))
        }).unwrap();
        assert!(super::super::qpdf_command().unwrap()
            .arg(original).arg("--rotate=+90:1").arg(&rotated).status().unwrap().success());
        let document = Document::open(&rotated).unwrap();
        assert_eq!(document.size(0).unwrap(), (12., 24.));
        let bitmap = document.render(0, 11, 22).unwrap();
        assert_eq!(bitmap.get_pixel(5, 4).0, [255, 0, 0]);
        assert_eq!(bitmap.get_pixel(5, 17).0, [0, 0, 255]);
        assert!(document.render(0, 6000, 6000).is_err());
    }
}
