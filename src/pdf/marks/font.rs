// Shape the labels into paths so a reader needs no locally installed font.
// The source PDF's own fonts and text objects are never re-encoded.
use super::Result;
use fontdb::{Database, Family, Query, Weight};
use std::{fmt::Write, sync::LazyLock};
use ttf_parser::{Face, OutlineBuilder};

static FONTS: LazyLock<Database> = LazyLock::new(|| {
    let mut db = Database::new();
    db.load_system_fonts();
    db
});

#[derive(Default)]
struct Path {
    code: String,
    x: f32,
    y: f32,
}
impl OutlineBuilder for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        (self.x, self.y) = (x, y);
        let _ = writeln!(self.code, "{x} {y} m");
    }
    fn line_to(&mut self, x: f32, y: f32) {
        (self.x, self.y) = (x, y);
        let _ = writeln!(self.code, "{x} {y} l");
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.curve_to(
            (self.x + 2. * cx) / 3.,
            (self.y + 2. * cy) / 3.,
            (x + 2. * cx) / 3.,
            (y + 2. * cy) / 3.,
            x,
            y,
        );
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        (self.x, self.y) = (x, y);
        let _ = writeln!(self.code, "{a:.3} {b:.3} {c:.3} {d:.3} {x} {y} c");
    }
    fn close(&mut self) {
        self.code.push_str("h\n");
    }
}

fn draw(face: Face<'_>, text: &str, size: f64, bold: bool) -> Option<(String, f64, f64)> {
    let scale = size / face.units_per_em() as f64;
    let mut code = String::new();
    let (mut left, mut bottom, mut right, mut top) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let mut pos = 0.;
    for ch in text.chars() {
        let id = face.glyph_index(ch)?;
        let mut glyph = Path::default();
        if !ch.is_whitespace() {
            let b = face.outline_glyph(id, &mut glyph)?;
            left = left.min(pos + f64::from(b.x_min) * scale);
            right = right.max(pos + f64::from(b.x_max) * scale);
            bottom = bottom.min(f64::from(b.y_min) * scale);
            top = top.max(f64::from(b.y_max) * scale);
            let fill = if bold && !face.is_bold() {
                "20 w 1 j B"
            } else {
                "f"
            };
            let _ = writeln!(
                code,
                "q {scale:.9} 0 0 {scale:.9} {pos:.5} 0 cm\n{}{fill}\nQ",
                glyph.code
            );
        }
        pos += f64::from(face.glyph_hor_advance(id)?) * scale;
    }
    if !(right > left && top > bottom) {
        return None;
    }
    Some((
        format!("1 0 0 1 {:.5} {:.5} cm\n{code}", -left, -bottom),
        right - left,
        top - bottom,
    ))
}
pub(super) fn outline(text: &str, name: &str, size: f64, bold: bool) -> Result<(String, f64, f64)> {
    if text.trim().is_empty() || text.chars().count() > 240 {
        return Err("文字长度须在 1 至 240 字之间。".into());
    }
    let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
    let names = [
        name.trim(),
        "Microsoft YaHei",
        "Microsoft YaHei UI",
        "SimSun",
        "PingFang SC",
        "Noto Sans CJK SC",
        "WenQuanYi Zen Hei",
        "Arial",
        "DejaVu Sans",
        "Liberation Sans",
    ];
    let mut ids = vec![];
    for family in names.into_iter().filter(|n| !n.is_empty()) {
        if let Some(id) = FONTS.query(&Query {
            families: &[Family::Name(family)],
            weight,
            ..Default::default()
        }) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        } else if !name.trim().is_empty() && family == name.trim() {
            return Err(format!("本机没有字体「{family}」，可留空自动选择。"));
        }
        if !name.trim().is_empty() {
            break;
        }
    }
    if name.trim().is_empty() {
        ids.extend(FONTS.faces().map(|f| f.id));
    }
    for id in ids {
        if let Some(Some(value)) = FONTS.with_face_data(id, |bytes, index| {
            draw(Face::parse(bytes, index).ok()?, text, size, bold)
        }) {
            return Ok(value);
        }
    }
    Err("字体无法完整显示所需文字。请换用包含这些字形的本机字体。".into())
}
