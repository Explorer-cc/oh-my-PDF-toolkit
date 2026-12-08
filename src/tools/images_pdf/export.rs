use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage};

use crate::pdf::{protect_output, raster_pdf::write_pages};

pub(super) fn save(inputs: &[PathBuf], output: &Path) -> Result<(), String> {
    protect_output(output, inputs.iter().map(PathBuf::as_path))?;
    write_pages(output, inputs.len(), |index| {
        let path = &inputs[index];
        load_page(path).map_err(|e| format!("第 {} 张图片（{}）：{e}", index + 1, path.display()))
    })
}

fn load_page(path: &Path) -> Result<(RgbImage, f32, f32), String> {
    let reader = ImageReader::open(path).and_then(ImageReader::with_guessed_format)
        .map_err(|e| format!("无法读取图片：{e}"))?;
    let mut decoder = reader.into_decoder().map_err(|e| format!("无法识别图片：{e}"))?;
    // Reading orientation requires direct decoder access; retain ImageReader::decode's allocation limit.
    let mut limits = image::Limits::default();
    limits.reserve(decoder.total_bytes()).and_then(|()| decoder.set_limits(limits))
        .map_err(|e| format!("图片超出解码限制：{e}"))?;
    let orientation = decoder.orientation().map_err(|e| format!("无法读取图片方向：{e}"))?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|e| format!("图片解码失败：{e}"))?;
    image.apply_orientation(orientation);
    let (w, h) = (image.width(), image.height());
    let rgb = if image.color().has_alpha() {
        // Composite and pack in place: each three-byte destination ends before the next RGBA pixel.
        let mut bytes = image.into_rgba8().into_raw();
        let pixels = bytes.len() / 4;
        for i in 0..pixels {
            let a = u16::from(bytes[4 * i + 3]);
            for c in 0..3 {
                let value = u16::from(bytes[4 * i + c]);
                bytes[3 * i + c] = (255 - ((255 - value) * a + 127) / 255) as u8;
            }
        }
        bytes.truncate(3 * pixels);
        RgbImage::from_raw(w, h, bytes).ok_or("图片像素数与尺寸不符")?
    } else {
        image.into_rgb8()
    };
    // Default to 96 pixels per inch; keep oversized panoramas within classic PDF page limits.
    let points_per_pixel = (72.0_f32 / 96.0).min(14_400.0 / w.max(h) as f32);
    Ok((rgb, w as f32 * points_per_pixel, h as f32 * points_per_pixel))
}
