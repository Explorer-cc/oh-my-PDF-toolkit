use super::{Pdf, Result, outlines, publish, run};
use crate::pdf::{qpdf_command, render::Document};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::codecs::jpeg::JpegEncoder;
use serde_json::json;
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mode {
    Lossless,
    Smart,
    Raster,
}
#[derive(Clone, Copy)]
pub(crate) struct Options {
    pub mode: Mode,
    pub level: usize,
    pub dpi: u32,
    pub bytes: Option<u64>,
}

fn structural(dir: &Path, mode: Mode, q: u8) -> Result<()> {
    let mut cmd = qpdf_command()?;
    cmd.current_dir(dir).args([
        "source.pdf",
        "--object-streams=generate",
        "--recompress-flate",
        "--compression-level=9",
        "--compress-streams=y",
        "--remove-unreferenced-resources=auto",
    ]);
    if mode == Mode::Smart {
        cmd.arg("--optimize-images")
            .arg(format!("--jpeg-quality={q}"));
    }
    run(cmd.arg("trial.pdf"))?;
    Ok(())
}

/// Rebuild each page from a JPEG stream on disk. No whole-document bitmap or
/// base64 JPEG array is retained between pages or between quality trials.
fn raster(source: &Pdf, document: &Document, dpi: u32, q: u8) -> Result<()> {
    let dir = source.dir.path();
    let mut json = json!({"qpdf":[{"jsonversion":2,"pdfversion":"1.7"},{
        "trailer":{"value":{"/Root":"1 0 R","/Size":3+3*document.len()}},
        "obj:1 0 R":{"value":{"/Type":"/Catalog","/Pages":"2 0 R"}}
    }]});
    let objects = &mut json["qpdf"][1];
    let mut pages = Vec::with_capacity(document.len());
    for i in 0..document.len() {
        let (w, h) = document.size(i)?;
        let rgb = document.render_large(i, dpi)?;
        let file = format!("page-{i}.jpg");
        let mut writer = File::create(dir.join(&file)).map_err(|e| e.to_string())?;
        JpegEncoder::new_with_quality(&mut writer, q)
            .encode_image(&rgb)
            .map_err(|e| format!("无法编码第 {} 页：{e}", i + 1))?;
        let n = 3 + i * 3;
        let page = format!("{n} 0 R");
        let im = format!("{} 0 R", n + 1);
        let paint = format!("{} 0 R", n + 2);
        objects[format!("obj:{im}")] = json!({"stream":{"dict":{"/Type":"/XObject","/Subtype":"/Image","/BitsPerComponent":8,
            "/ColorSpace":"/DeviceRGB","/Width":rgb.width(),"/Height":rgb.height(),"/Filter":"/DCTDecode"},"datafile":file}});
        objects[format!("obj:{paint}")] = json!({"stream":{"dict":{},"data":STANDARD.encode(format!("q {w} 0 0 {h} 0 0 cm /Image Do Q\n"))}});
        objects[format!("obj:{page}")] = json!({"value":{"/Type":"/Page","/Parent":"2 0 R","/MediaBox":[0,0,w,h],"/Contents":paint,"/Resources":{"/XObject":{"/Image":im}}}});
        pages.push(page);
    }
    objects["obj:2 0 R"] = json!({"value":{"/Type":"/Pages","/Count":pages.len(),"/Kids":pages}});
    let mut writer =
        BufWriter::new(File::create(dir.join("pages.json")).map_err(|e| e.to_string())?);
    serde_json::to_writer(&mut writer, &json).map_err(|e| e.to_string())?;
    writer.flush().map_err(|e| e.to_string())?;
    drop(writer);
    run(qpdf_command()?.current_dir(dir).args([
        "--json-input",
        "pages.json",
        "--object-streams=disable",
        "trial.pdf",
    ]))?;
    let mut rebuilt = Pdf::edit(&dir.join("trial.pdf"))?;
    let entries = outlines::entries(source)?;
    if !entries.is_empty() {
        outlines::patch(&mut rebuilt, &entries)?;
        fs::copy(rebuilt.modified()?, dir.join("trial.pdf")).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn size(path: &Path) -> Result<u64> {
    path.metadata().map(|s| s.len()).map_err(|e| e.to_string())
}
fn pretty(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.)
    } else {
        format!("{:.2} MB", n as f64 / 1048576.)
    }
}
pub(crate) fn compress(input: &Path, output: &Path, o: Options) -> Result<String> {
    if o.level > 2 || !(36..=1200).contains(&o.dpi) {
        return Err("压缩参数超出范围。".into());
    }
    let source = Pdf::edit(input)?;
    let dir = source.dir.path();
    let src = dir.join("source.pdf");
    let original = size(&src)?;
    if o.mode != Mode::Raster && o.bytes.is_some_and(|target| original <= target) {
        publish(&src, output)?;
        return Ok(format!(
            "{} · 原文件已达到目标，保留原始画质 · 节省 0%",
            pretty(original)
        ));
    }
    let trial = dir.join("trial.pdf");
    let best = dir.join("best.pdf");
    let raster_doc = if o.mode == Mode::Raster {
        let doc = Document::open(&src)?;
        let limit = doc.large_dpi_limit()?;
        if limit < 36 {
            return Err("页面过大，最低 36 DPI 仍超出图片化限制。".into());
        }
        if o.dpi > limit {
            return Err(format!("此文件图片化最高支持 {limit} DPI，请降低分辨率。"));
        }
        Some(doc)
    } else {
        None
    };
    let mut chosen: Option<(u64, u32, u8)> = None;
    // Compare sizes for every trial, never assume image recompression is
    // monotonic and never use the previous trial as input.
    let mut test = |dpi: u32, q: u8| -> Result<bool> {
        if let Some(doc) = &raster_doc {
            raster(&source, doc, dpi, q)?
        } else {
            structural(dir, o.mode, q)?
        }
        let len = size(&trial)?;
        let fits = o.bytes.is_none_or(|n| len <= n);
        if chosen.is_none_or(|(old, pixels, quality)| {
            if o.bytes.is_some_and(|n| old <= n) {
                fits && (dpi, q) > (pixels, quality)
            } else {
                len < old
            }
        }) {
            fs::copy(&trial, &best).map_err(|e| e.to_string())?;
            chosen = Some((len, dpi, q));
        }
        Ok(fits)
    };
    if o.bytes.is_none() || o.mode == Mode::Lossless {
        test(o.dpi, [91, 75, 48][o.level])?;
    } else {
        let mut dpi = o.dpi;
        if !test(dpi, 95)? {
            loop {
                if test(dpi, 15)? {
                    let (mut l, mut r) = (16, 94);
                    while l <= r {
                        let q = l + (r - l) / 2;
                        if test(dpi, q)? { l = q + 1 } else { r = q - 1 }
                    }
                    break;
                }
                if o.mode != Mode::Raster || dpi <= 36 {
                    break;
                }
                dpi = (dpi / 2).max(36);
            }
        }
    }
    let (len, dpi, q) = chosen.ok_or("无法生成压缩结果。")?;
    let (path, actual, detail): (PathBuf, u64, String) =
        if len >= original && o.mode != Mode::Raster {
            (src, original, "已采用较小的原文件副本".into())
        } else {
            let detail = match o.mode {
                Mode::Lossless => "无损".into(),
                Mode::Smart => format!("智能 · 质量 {q}"),
                Mode::Raster => format!("图片化 · {dpi} DPI · 质量 {q}"),
            };
            (best, len, detail)
        };
    if crate::pdf::page_ops::page_count(&path)? != source.len() {
        return Err("输出页数不匹配，已取消保存。".into());
    }
    publish(&path, output)?;
    let ratio = 100. * (1. - actual as f64 / original as f64);
    let target = if o.bytes.is_some_and(|n| actual > n) {
        "未达到目标大小 · "
    } else {
        ""
    };
    Ok(format!(
        "{target}{} → {} · {} {:.1}% · {detail}",
        pretty(original),
        pretty(actual),
        if ratio < 0. { "增加" } else { "节省" },
        ratio.abs()
    ))
}
