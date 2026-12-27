//! Pixel operations used for both preview and output.
use super::{Region, Settings};
use image::{Rgb, RgbImage, imageops};

fn level(v: f32) -> u8 {
    v.round().clamp(0., 255.) as u8
}
fn gray(pixel: Rgb<u8>) -> u8 {
    let [r, g, b] = pixel.0.map(u32::from);
    ((77 * r + 150 * g + 29 * b + 128) >> 8) as u8
}

pub(super) fn enhance(mut image: RgbImage, settings: &Settings) -> RgbImage {
    if settings.enabled("smooth") {
        image = mean(&image);
    }
    if settings.enabled("sharp") {
        image = imageops::unsharpen(&image, 1.1, 4);
    }
    let bright = settings.get("bright") as f32;
    let contrast = (settings.get("contrast") as f32 * 0.01 + 1.).powi(2);
    let white = settings.get("white") as f32;
    let gray_only = settings.enabled("gray");
    let invert = settings.enabled("invert");
    let threshold = settings.get("bw");
    for pixel in image.pixels_mut() {
        for c in &mut pixel.0 {
            let v = (*c as f32 - 128.) * contrast + 128. + bright;
            // A shoulder controlled by the user lifts faint paper tones,
            // leaving mid-tones and ink below 128 unchanged.
            *c = level(v + ((v - 128.) / 127.).max(0.).powi(2) * white);
        }
        if threshold > 0 || gray_only {
            let mut g = gray(*pixel);
            if threshold > 0 {
                g = if i32::from(g) < threshold { 0 } else { 255 }
            }
            *pixel = Rgb([g; 3]);
        }
        if invert {
            pixel.0 = pixel.0.map(|c| 255 - c)
        }
    }
    image
}

pub(crate) fn mean(image: &RgbImage) -> RgbImage {
    let (w, h) = image.dimensions();
    RgbImage::from_fn(w, h, |x, y| {
        let mut sums = [0u32; 3];
        let mut count = 0;
        for v in y.saturating_sub(1)..=(y + 1).min(h - 1) {
            for u in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                for (sum, c) in sums.iter_mut().zip(image.get_pixel(u, v).0) {
                    *sum += u32::from(c)
                }
                count += 1;
            }
        }
        Rgb(sums.map(|s| ((s + count / 2) / count) as u8))
    })
}

fn sample(x: u32, y: u32, salt: u32) -> f32 {
    let mut a = x.wrapping_mul(0x9e3779b1) ^ y.wrapping_mul(0x243f6a89) ^ salt;
    a = (a ^ (a >> 16)).wrapping_mul(0x7feb352d);
    a = (a ^ (a >> 15)).wrapping_mul(0x846ca68b);
    (a ^ (a >> 16)) as f32 / u32::MAX as f32
}

pub(super) fn simulate(
    mut image: RgbImage,
    index: usize,
    settings: &Settings,
) -> (RgbImage, String) {
    let hash = index as u32 + 137;
    let angle = (sample(83, 13, hash) * 2. - 1.) * settings.get("jitter") as f32 / 10.;
    image = rotate(image, angle);
    let (w, h) = image.dimensions();
    let short = w.min(h) as f32;
    let sigma = short * settings.get("blur") as f32 / 10000.;
    if sigma > 0.05 {
        image = imageops::blur(&image, sigma.min(4.));
    }
    let border = short * settings.get("border") as f32 / 1000.;
    let shadow = settings.get("shade") as f32;
    let noise = settings.get("grain") as f32;
    let tone = settings.get("paper") as f32;
    for (x, y, p) in image.enumerate_pixels_mut() {
        let edge = x.min(w - 1 - x).min(y.min(h - 1 - y)) as f32;
        if edge < border {
            *p = Rgb([24; 3]);
            continue;
        }
        let dark = shadow * (1. - (edge - border) / (short * 0.1)).clamp(0., 1.).powi(2);
        let grain = noise * (sample(x, y, hash) * 2. - 1.);
        for (c, tint) in p.0.iter_mut().zip([0.4, 0.65, 1.]) {
            *c = level(*c as f32 * (1. - tone * tint / 255.) + grain - dark);
        }
    }
    (
        image,
        format!("当前页倾斜 {angle:.2}°，另存时采用相同角度。"),
    )
}

/// Rotate about the centre with inverse mapping and bilinear interpolation.
/// Keep the original physical page dimensions.
fn rotate(image: RgbImage, angle: f32) -> RgbImage {
    if angle.abs() < 0.00001 {
        return image;
    }
    let (sin, cos) = angle.to_radians().sin_cos();
    let (w, h) = image.dimensions();
    let cx = (w - 1) as f32 / 2.;
    let cy = (h - 1) as f32 / 2.;
    RgbImage::from_fn(w, h, |x, y| {
        let dx = x as f32 - cx;
        let dy = y as f32 - cy;
        let sx = cos * dx + sin * dy + cx;
        let sy = cos * dy - sin * dx + cy;
        if sx < 0. || sy < 0. || sx > w as f32 - 1. || sy > h as f32 - 1. {
            return Rgb([255; 3]);
        }
        let (i, j) = (sx as u32, sy as u32);
        let (i2, j2) = ((i + 1).min(w - 1), (j + 1).min(h - 1));
        let (a, b) = (sx.fract(), sy.fract());
        let line = |k, channel: usize| {
            f32::from(image.get_pixel(i, k)[channel]) * (1. - a)
                + f32::from(image.get_pixel(i2, k)[channel]) * a
        };
        Rgb(std::array::from_fn(|ch| {
            level(line(j, ch) * (1. - b) + line(j2, ch) * b)
        }))
    })
}

/// Maximise row projection contrast. Sample the same small analysis render for
/// both preview and export so scaling cannot flip a borderline decision.
pub(super) fn correction(image: &RgbImage) -> Option<f32> {
    let (w, h) = image.dimensions();
    let mut points = vec![];
    for (x, y, p) in image.enumerate_pixels() {
        if x < w / 30 || y < h / 30 || x >= w - w / 30 || y >= h - h / 30 {
            continue;
        }
        if gray(*p) < 155 {
            points.push((x as f32, y as f32));
        }
    }
    if points.len() < 100 || points.len() > w as usize * h as usize / 3 {
        return None;
    }
    let step = points.len().div_ceil(32000);
    let mut bins = vec![0u32; (h + 2 * w + 3) as usize];
    let mut scores = Vec::new();
    // Sample just outside the supported interval to reject a clipped peak.
    for n in -105..=105 {
        bins.fill(0);
        let slope = (n as f32 * 0.1).to_radians().tan();
        for &(x, y) in points.iter().step_by(step) {
            bins[(y + x * slope + w as f32).round() as usize] += 1;
        }
        let score = bins
            .iter()
            .map(|&n| u64::from(n) * u64::from(n))
            .sum::<u64>();
        scores.push((score, n));
    }
    let flat = scores[105].0;
    scores.sort_unstable();
    let &(best, angle) = scores.last()?;
    // No dominant peak, already level or a peak at the search limit.
    if angle == 0
        || !(-100..=100).contains(&angle)
        || best * 100 < flat * 105
        || best * 100 < scores[105].0 * 125
    {
        None
    } else {
        Some(angle as f32 / 10.)
    }
}

pub(super) fn deskew(
    image: RgbImage,
    angle: Option<f32>,
    settings: &Settings,
) -> (RgbImage, String) {
    let Some(angle) = angle else {
        return (image, "方向已正或缺少可靠依据，保留本页方向和边界。".into());
    };
    let mut image = rotate(image, angle);
    if settings.enabled("trim") {
        let (w, h) = image.dimensions();
        // Ignore solid black scanner edges when searching for content.
        let mut bounds = [0, 0, w, h];
        let row = |y| {
            (0..w)
                .filter(|&x| gray(*image.get_pixel(x, y)) < 55)
                .count() as u32
                > w * 8 / 10
        };
        let col = |x| {
            (0..h)
                .filter(|&y| gray(*image.get_pixel(x, y)) < 55)
                .count() as u32
                > h * 8 / 10
        };
        while bounds[1] < h / 10 && row(bounds[1]) {
            bounds[1] += 1;
        }
        while bounds[3] > h - h / 10 && row(bounds[3] - 1) {
            bounds[3] -= 1;
        }
        while bounds[0] < w / 10 && col(bounds[0]) {
            bounds[0] += 1;
        }
        while bounds[2] > w - w / 10 && col(bounds[2] - 1) {
            bounds[2] -= 1;
        }
        let mut area = [w, h, 0, 0];
        for (x, y, p) in image.enumerate_pixels() {
            if x < bounds[0] || x >= bounds[2] || y < bounds[1] || y >= bounds[3] || gray(*p) >= 245
            {
                continue;
            }
            area = [
                area[0].min(x),
                area[1].min(y),
                area[2].max(x + 1),
                area[3].max(y + 1),
            ];
        }
        if area[0] < area[2] && area[1] < area[3] {
            let (cw, ch) = (area[2] - area[0], area[3] - area[1]);
            let mut sheet = RgbImage::from_pixel(w, h, Rgb([255; 3]));
            let content = imageops::crop_imm(&image, area[0], area[1], cw, ch);
            imageops::replace(
                &mut sheet,
                &*content,
                i64::from((w - cw) / 2),
                i64::from((h - ch) / 2),
            );
            image = sheet;
        }
    }
    (image, format!("本页校正角度 {angle:.1}°"))
}

pub(super) fn mask(image: &mut RgbImage, area: Region, rgb: Rgb<u8>) {
    let [x, y, right, bottom] = area.pixels(image.width(), image.height());
    for row in y..bottom {
        for col in x..right {
            image.put_pixel(col, row, rgb)
        }
    }
}
