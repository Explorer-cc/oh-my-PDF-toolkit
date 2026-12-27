use crate::pdf::render::Document;
use image::{GenericImageView, Rgb, RgbImage, codecs::jpeg::JpegEncoder};
use std::cell::RefCell;
use std::io::{BufWriter, Write};

const BAND: u32 = 256;

#[derive(Clone, Copy)]
pub(super) struct Format {
    pub dpi: u32,
    pub quality: Option<u8>,
}
impl Format {
    pub fn extension(self) -> &'static str {
        if self.quality.is_some() { "jpg" } else { "png" }
    }
    pub fn encode(self, doc: &Document, index: usize, target: impl Write) -> Result<(), String> {
        let mut output = BufWriter::new(target);
        let size = doc.size(index)?;
        let unit = |n: f32| (f64::from(n) * f64::from(self.dpi) / 72.).round().max(1.) as u32;
        let (w, h) = (unit(size.0), unit(size.1));
        if w.max(h) > 32768 || u64::from(w) * u64::from(h) > 320_000_000 {
            return Err(format!("尺寸 {w} × {h} 过大，请降低分辨率"));
        }
        if let Some(q) = self.quality {
            // JPEG requests 8×8 blocks in row order. Bound memory to one band,
            // retaining the first PDFium error until the encoder returns.
            let view = BandView {
                doc,
                index,
                w,
                h,
                cache: RefCell::new(Ok((u32::MAX, RgbImage::new(0, 0)))),
            };
            let mut encoder = JpegEncoder::new_with_quality(&mut output, q);
            encoder.set_pixel_density(image::codecs::jpeg::PixelDensity::dpi(self.dpi as u16));
            encoder.encode_image(&view).map_err(|e| e.to_string())?;
            view.cache.into_inner()?;
        } else {
            let mut encoder = png::Encoder::new(&mut output, w, h);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let ppm = (self.dpi as f64 / 0.0254).round() as u32;
            encoder.set_pixel_dims(Some(png::PixelDimensions {
                xppu: ppm,
                yppu: ppm,
                unit: png::Unit::Meter,
            }));
            let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
            let mut stream = writer.stream_writer().map_err(|e| e.to_string())?;
            for y in (0..h).step_by(BAND as usize) {
                let band = doc.strip(index, w, h, y, (h - y).min(BAND))?;
                stream.write_all(band.as_raw()).map_err(|e| e.to_string())?;
            }
            stream.finish().map_err(|e| e.to_string())?;
            writer.finish().map_err(|e| e.to_string())?;
        }
        output.flush().map_err(|e| e.to_string())
    }
}

struct BandView<'a> {
    doc: &'a Document,
    index: usize,
    w: u32,
    h: u32,
    cache: RefCell<Result<(u32, RgbImage), String>>,
}
impl GenericImageView for BandView<'_> {
    type Pixel = Rgb<u8>;
    fn dimensions(&self) -> (u32, u32) {
        (self.w, self.h)
    }
    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        let top = y / BAND * BAND;
        let mut cache = self.cache.borrow_mut();
        if matches!(&*cache,Ok((prev,_)) if *prev!=top) {
            *cache = self
                .doc
                .strip(self.index, self.w, self.h, top, (self.h - top).min(BAND))
                .map(|image| (top, image));
        }
        match &*cache {
            Ok((_, img)) => *img.get_pixel(x, y - top),
            Err(_) => Rgb([255; 3]),
        }
    }
}
