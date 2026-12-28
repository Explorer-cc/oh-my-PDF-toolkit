use super::turn;
use image::{DynamicImage, ImageDecoder, ImageReader, Rgb, RgbImage, imageops};
use std::path::Path;

fn decode(path: &Path) -> Result<RgbImage, String> {
    let reader = ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|e| format!("无法读取图片：{e}"))?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("无法识别图片：{e}"))?;
    // Reading orientation requires direct decoder access; retain ImageReader::decode's allocation limit.
    let mut limits = image::Limits::default();
    limits
        .reserve(decoder.total_bytes())
        .and_then(|()| decoder.set_limits(limits))
        .map_err(|e| format!("图片超出解码限制：{e}"))?;
    let orientation = decoder
        .orientation()
        .map_err(|e| format!("无法读取图片方向：{e}"))?;
    let mut image =
        DynamicImage::from_decoder(decoder).map_err(|e| format!("图片解码失败：{e}"))?;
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
    Ok(rgb)
}

#[derive(Debug, Clone)]
pub(crate) struct Layout {
    pub paper: Option<[f64; 2]>,
    pub margin: [f64; 4],
    pub center: bool,
    pub fit: i32,
    pub dpi: u32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            paper: None,
            margin: [0.; 4],
            center: true,
            fit: 0,
            dpi: 96,
        }
    }
}

fn pixels(mm: f64, dpi: u32) -> f64 {
    mm * dpi as f64 / 25.4
}

fn fits_canvas([w, h]: [f64; 2]) -> bool {
    w.round().max(1.) * h.round().max(1.) <= 64_000_000.
}

pub(crate) fn paper_dpi_limit(paper: [f64; 2]) -> u32 {
    crate::pdf::render::max_dpi(|dpi| fits_canvas(paper.map(|mm| pixels(mm, dpi))))
}

pub(crate) fn render(
    path: &Path,
    angle: i32,
    layout: &Layout,
    limit: Option<u32>,
) -> Result<(RgbImage, f32, f32), String> {
    let rgb = turn(decode(path)?, angle);
    let (w, h) = (rgb.width() as f64, rgb.height() as f64);
    let dpi = layout.dpi;
    if !(1..=1200).contains(&dpi) || w <= 0. || h <= 0. {
        return Err("图片尺寸或 DPI 无效".into());
    }
    let [top, right, bottom, left] = layout.margin.map(|n| pixels(n, dpi));
    let [pw, ph] = layout
        .paper
        .map(|size| size.map(|n| pixels(n, dpi)))
        .unwrap_or([w + left + right, h + top + bottom]);
    // A downscaled thumbnail must not approve an unexportable full canvas.
    // With no paper or margins the original bitmap is reused directly.
    if (layout.paper.is_some() || layout.margin != [0.; 4]) && !fits_canvas([pw, ph]) {
        let max = if let Some(paper) = layout.paper {
            paper_dpi_limit(paper)
        } else {
            let [t, r, b, l] = layout.margin;
            crate::pdf::render::max_dpi(|d| {
                fits_canvas([
                    w + pixels(l, d) + pixels(r, d),
                    h + pixels(t, d) + pixels(b, d),
                ])
            })
        };
        return Err(if max == 0 {
            "图片加边距后超过 6400 万像素，请减小图片或边距。".into()
        } else {
            format!("输出超过 6400 万像素，当前尺寸最高支持 {max} DPI。")
        });
    }
    let (cw, ch) = (pw - left - right, ph - top - bottom);
    if !(cw >= 1. && ch >= 1.) {
        return Err("纸张太小或边距过大，请检查纸张尺寸和 DPI".into());
    }
    let unit = (72.0 / dpi as f64).min(14400. / pw.max(ph));
    let (ptw, pth) = ((pw * unit) as f32, (ph * unit) as f32);
    let fit = if layout.paper.is_none() {
        1.
    } else {
        match layout.fit {
            1 => (cw / w).max(ch / h),
            2 => 1.,
            _ => (cw / w).min(ch / h),
        }
    };
    let scale = limit.map_or(1., |n| (n as f64 / pw.max(ph)).min(1.));
    let (ow, oh) = (
        (pw * scale).round().max(1.) as u32,
        (ph * scale).round().max(1.) as u32,
    );
    if layout.paper.is_none() && layout.margin == [0.; 4] && scale == 1. {
        return Ok((rgb, ptw, pth));
    }
    // Clip in source coordinates before resizing. A panoramic image filling a
    // portrait page must not allocate a bitmap several screens wide.
    let offset = if layout.center { 0.5 } else { 0. };
    let src_w = (cw / fit).round().max(1.).min(w);
    let src_h = (ch / fit).round().max(1.).min(h);
    let clip = imageops::crop_imm(
        &rgb,
        ((w - src_w) * offset).round() as u32,
        ((h - src_h) * offset).round() as u32,
        src_w as u32,
        src_h as u32,
    );
    let (sw, sh) = ((w * fit).min(cw), (h * fit).min(ch));
    let (dw, dh) = (
        (sw * scale).round().max(1.) as u32,
        (sh * scale).round().max(1.) as u32,
    );
    let dx = ((left + (cw - sw) * offset) * scale).round() as i64;
    let dy = ((top + (ch - sh) * offset) * scale).round() as i64;
    let resized = imageops::resize(&*clip, dw, dh, imageops::FilterType::Triangle);
    let mut page = RgbImage::from_pixel(ow, oh, Rgb([255; 3]));
    imageops::replace(&mut page, &resized, dx, dy);
    Ok((page, ptw, pth))
}
