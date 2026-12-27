mod font;
use super::{structure::Pdf, width::Objects};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fmt::Write as _,
    io::Write as _,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, String>;
const PT: f64 = 72. / 25.4;
#[derive(Clone, Debug)]
pub(crate) struct Style {
    pub font: String,
    pub color: String,
    pub size: i32,
    pub bold: bool,
    pub angle: i32,
}
#[derive(Clone, Debug)]
pub(crate) struct Numbering {
    pub format: i32,
    pub template: String,
    pub first: usize,
    pub start: usize,
    pub anchor: i32,
    pub mx: i32,
    pub my: i32,
    pub mirror: bool,
    pub prefix: String,
    pub suffix: String,
    pub digits: usize,
}
#[derive(Clone, Debug)]
pub(crate) struct Watermark {
    pub pages: String,
    pub text: String,
    pub image: Option<PathBuf>,
    pub opacity: i32,
    pub width: i32,
    pub x: f32,
    pub y: f32,
    pub below: bool,
    pub tile: bool,
    pub gap: i32,
}
pub(crate) enum Mode {
    Number(Numbering),
    Watermark(Watermark),
}
pub(crate) struct Job {
    pub style: Style,
    pub mode: Mode,
}
fn roman(mut value: usize) -> Result<String> {
    if !(1..=3999).contains(&value) {
        return Err("罗马数字支持 1 至 3999。".into());
    }
    let mut out = String::new();
    for (n, t) in [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while value >= n {
            out.push_str(t);
            value -= n;
        }
    }
    Ok(out)
}
impl Numbering {
    fn label(&self, i: usize, total: usize, offset: usize) -> Result<String> {
        let n = self.start + (i + 1 - self.first) + offset;
        let total = total.saturating_sub(self.first - 1);
        Ok(match self.format {
            1 => format!("第 {n} 页"),
            2 => format!("第 {n} 页，共 {total} 页"),
            3 => format!("Page {n} of {total}"),
            4 => roman(n)?,
            5 => self
                .template
                .replace("{num}", &n.to_string())
                .replace("{total}", &total.to_string()),
            6 => format!(
                "{}{:0width$}{}",
                self.prefix,
                n,
                self.suffix,
                width = self.digits
            ),
            _ => n.to_string(),
        })
    }
}
fn stream(mut dict: Value, data: &[u8]) -> Result<Value> {
    let mut zip = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zip.write_all(data).map_err(|e| e.to_string())?;
    dict["/Filter"] = json!("/FlateDecode");
    Ok(json!({"dict":dict,"data":STANDARD.encode(zip.finish().map_err(|e|e.to_string())?)}))
}
struct Art {
    id: String,
    w: f64,
    h: f64,
    image: bool,
}
fn picture(doc: &mut Pdf, path: &Path, mm: i32) -> Result<Art> {
    let mut reader = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(180_000_000);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|e| format!("无法读取水印：{e}"))?
        .into_rgba8();
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return Err("水印图像为空".into());
    }
    let mut rgb = Vec::new();
    let mut alpha = Vec::new();
    for px in image.pixels() {
        rgb.extend_from_slice(&px.0[..3]);
        alpha.push(px[3]);
    }
    let mut dict = json!({"/Type":"/XObject","/Subtype":"/Image","/Width":w,"/Height":h,"/ColorSpace":"/DeviceRGB","/BitsPerComponent":8});
    if alpha.iter().any(|a| *a != 255) {
        let mut mask = dict.clone();
        mask["/ColorSpace"] = json!("/DeviceGray");
        dict["/SMask"] = json!(doc.new_stream(stream(mask, &alpha)?));
    }
    let width = mm as f64 * PT;
    Ok(Art {
        id: doc.new_stream(stream(dict, &rgb)?),
        w: width,
        h: width * h as f64 / w as f64,
        image: true,
    })
}
fn label(doc: &mut Pdf, style: &Style, text: &str) -> Result<Art> {
    let color = style.color.trim().trim_start_matches('#');
    if color.len() != 6 || !color.is_ascii() {
        return Err("颜色请填写六位十六进制值，如 #126D68。".into());
    }
    let c = u32::from_str_radix(color, 16).map_err(|_| "颜色格式无效")?;
    let rgb = format!(
        "{:.5} {:.5} {:.5}",
        (c >> 16) as f64 / 255.,
        ((c >> 8) & 255) as f64 / 255.,
        (c & 255) as f64 / 255.
    );
    let (outline, w, h) = font::outline(text, &style.font, style.size as f64, style.bold)?;
    let dict =
        json!({"/Type":"/XObject","/Subtype":"/Form","/BBox":[-1,-1,w+1.,h+1.],"/Resources":{}});
    let id = doc.new_stream(stream(
        dict,
        format!("{rgb} rg {rgb} RG\n{outline}").as_bytes(),
    )?);
    Ok(Art {
        id,
        w,
        h,
        image: false,
    })
}
fn resource(doc: &Pdf, resources: &mut Value, kind: &str, target: Value) -> Result<String> {
    let mut table = doc.resolve(&resources[kind]).clone();
    if table.is_null() {
        table = json!({})
    }
    let entries = table.as_object_mut().ok_or("资源表不可用")?;
    let mut n = 0;
    while entries.contains_key(&format!("/Om{n}")) {
        n += 1;
    }
    let key = format!("/Om{n}");
    entries.insert(key.clone(), target);
    resources[kind] = table;
    Ok(key)
}
fn paint(doc: &mut Pdf, i: usize, job: &Job, art: &Art) -> Result<()> {
    let page = &doc.data["pages"][i];
    let id = page["object"].as_str().ok_or("缺少页面引用")?.to_owned();
    let mut base = doc.dict(&id).clone();
    if !base.is_object() {
        return Err("无效的页面字典".into());
    }
    let obj = Objects(&doc.data["qpdf"][1]);
    let ([l, b, r, t], axis) = obj.geometry(&base)?;
    let unit = obj.unit(&base)?;
    let mut size = [(r - l) * unit, (t - b) * unit];
    if axis == 1 {
        size.swap(0, 1)
    }
    let [pw, ph] = size;
    let inv = 1. / unit;
    let transform = match obj
        .inherited(&base, "/Rotate")?
        .as_i64()
        .unwrap_or_default()
        .rem_euclid(360)
    {
        90 => [0., inv, -inv, 0., r, b],
        180 => [-inv, 0., 0., -inv, r, t],
        270 => [0., -inv, inv, 0., l, t],
        _ => [inv, 0., 0., inv, l, b],
    };
    let mut res = obj.inherited(&base, "/Resources")?.clone();
    if res.is_null() {
        res = json!({})
    }
    if !res.is_object() {
        return Err("无效的页面资源".into());
    }
    let name = resource(doc, &mut res, "/XObject", json!(art.id))?;
    let angle = (job.style.angle as f64).to_radians();
    let (s, c) = angle.sin_cos();
    let (bw, bh) = (
        art.w * c.abs() + art.h * s.abs(),
        art.h * c.abs() + art.w * s.abs(),
    );
    let mut code = String::from("q\n");
    for n in transform {
        let _ = write!(code, "{n:.9} ");
    }
    code.push_str("cm\n");
    let mut under = false;
    let (cx, cy, tiling) = match &job.mode {
        Mode::Number(n) => {
            let mut col = n.anchor % 3;
            if n.mirror && i % 2 == 1 {
                col = 2 - col;
            }
            let row = n.anchor / 3;
            let x = match col {
                0 => n.mx as f64 * PT + bw / 2.,
                1 => pw / 2.,
                _ => pw - n.mx as f64 * PT - bw / 2.,
            };
            let y = match row {
                0 => ph - n.my as f64 * PT - bh / 2.,
                1 => ph / 2.,
                _ => n.my as f64 * PT + bh / 2.,
            };
            if x - bw / 2. < -0.001
                || x + bw / 2. > pw + 0.001
                || y - bh / 2. < -0.001
                || y + bh / 2. > ph + 0.001
            {
                return Err(format!("第 {} 页放不下编号，请减小字号或边距。", i + 1));
            }
            code.push_str("/Artifact << /Type /Pagination >> BDC\n");
            (x, y, None)
        }
        Mode::Watermark(m) => {
            under = m.below;
            let alpha = m.opacity as f64 / 100.;
            let gs = resource(
                doc,
                &mut res,
                "/ExtGState",
                json!({"/Type":"/ExtGState","/ca":alpha,"/CA":alpha}),
            )?;
            let _ = writeln!(
                code,
                "/Artifact << /Type /Pagination /Subtype /Watermark >> BDC\n{gs} gs"
            );
            (
                m.x as f64 * pw,
                (1. - m.y as f64) * ph,
                m.tile.then_some(m.gap as f64 * PT),
            )
        }
    };
    let (dx, dy, cols, rows) = if let Some(g) = tiling {
        let (dx, dy) = (bw + g, bh + g);
        let (cols, rows) = ((pw / dx).ceil(), (ph / dy).ceil());
        if !cols.is_finite() || !rows.is_finite() || cols * rows > 2500. {
            return Err("平铺次数过多，请增加间距或尺寸。".into());
        }
        (dx, dy, cols as i32, rows as i32)
    } else {
        (0., 0., 0, 0)
    };
    let (u, v) = if art.image { (art.w, art.h) } else { (1., 1.) };
    for j in -rows..=rows {
        for k in -cols..=cols {
            let x = cx + dx * k as f64;
            let y = cy + dy * j as f64;
            if x + bw / 2. < 0. || y + bh / 2. < 0. || x - bw / 2. > pw || y - bh / 2. > ph {
                continue;
            }
            let tx = x - (c * art.w - s * art.h) / 2.;
            let ty = y - (s * art.w + c * art.h) / 2.;
            let _ = writeln!(
                code,
                "q {:.8} {:.8} {:.8} {:.8} {tx:.6} {ty:.6} cm {name} Do Q",
                c * u,
                s * u,
                -s * v,
                c * v
            );
        }
    }
    code.push_str("EMC\nQ\n");
    let mut refs = page["contents"].as_array().cloned().unwrap_or_default();
    if refs.iter().any(|r| r.as_str().is_none()) {
        return Err("页面内容流引用无效".into());
    }
    let overlay = json!(doc.new_stream(stream(json!({}), code.as_bytes())?));
    if under {
        refs.insert(0, overlay);
    } else {
        refs.insert(0, json!(doc.new_stream(stream(json!({}), b"q\n")?)));
        refs.push(json!(doc.new_stream(stream(json!({}), b"\nQ\n")?)));
        refs.push(overlay);
    }
    base["/Resources"] = res;
    base["/Contents"] = Value::Array(refs);
    doc.set(&id, base);
    Ok(())
}
fn apply(doc: &mut Pdf, job: &Job, offset: usize, only: Option<usize>) -> Result<()> {
    match &job.mode {
        Mode::Number(n) => {
            if n.first == 0 || n.first > doc.len() {
                return Err("开始页超出文档范围。".into());
            }
            for i in n.first - 1..doc.len() {
                if only.is_some_and(|j| j != i) {
                    continue;
                }
                let art = label(doc, &job.style, &n.label(i, doc.len(), offset)?)?;
                paint(doc, i, job, &art)?;
            }
        }
        Mode::Watermark(m) => {
            let indices = super::pages(&m.pages, doc.len())?
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>();
            let art = if let Some(path) = &m.image {
                picture(doc, path, m.width)?
            } else {
                label(doc, &job.style, &m.text)?
            };
            for i in indices {
                if only.is_none_or(|j| i == j) {
                    paint(doc, i, job, &art)?;
                }
            }
        }
    }
    Ok(())
}
pub(crate) fn preview(
    source: &Path,
    job: &Job,
    offset: usize,
    index: usize,
) -> Result<(image::RgbImage, usize)> {
    let mut doc = Pdf::edit(source)?;
    let i = index.min(doc.len() - 1);
    apply(&mut doc, job, offset, Some(i))?;
    let path = doc.modified()?;
    Ok((super::structure::preview(&path, i + 1)?, doc.len()))
}
pub(crate) fn save(input: &Path, out: &Path, job: &Job, offset: usize) -> Result<usize> {
    super::page_ops::ensure_new(out, input)?;
    let mut pdf = Pdf::edit(input)?;
    let count = pdf.len();
    apply(&mut pdf, job, offset, None)?;
    pdf.write(out)?;
    Ok(count)
}

#[cfg(test)]
mod tests;
