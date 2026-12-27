mod content;
mod document;
mod rewrite;
mod score;

use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde_json::Value;
use tempfile::{NamedTempFile, TempDir};

use super::{qpdf_command, source_snapshot};
use content::{Paint, Style};
use document::Pdf;
use score::{Candidates, Subject};

pub(crate) struct Scan {
    pub(crate) pages: usize,
    pub(crate) groups: Vec<Group>,
    pub(crate) notice: String,
    source: PathBuf,
    dir: TempDir,
    frames: Vec<Frame>,
    proof: Mutex<Option<(Vec<usize>, NamedTempFile)>>,
}

#[derive(Default)]
pub(crate) struct Group {
    pub(crate) title: String,
    pub(crate) reasons: String,
    pub(crate) score: u8,
    pub(crate) pages: Vec<usize>,
    pub(crate) occurrences: usize,
    pub(crate) recommended: bool,
    hits: Vec<Hit>,
}

// Each Form invocation has its own frame: one resource can be painted both as
// a watermark and as ordinary foreground artwork, even on the same page.
struct Frame {
    page: usize,
    object: String,
    caller: Option<(usize, Range<usize>)>,
}

struct Hit {
    frame: usize,
    location: Location,
}

enum Location {
    Paint(Range<usize>),
    Path(Range<usize>),
    Annotation(usize),
}

impl Location {
    fn order(&self) -> (bool, usize) {
        match self {
            Self::Paint(r) | Self::Path(r) => (false, r.start),
            Self::Annotation(n) => (true, *n),
        }
    }
}

pub(crate) fn scan(source: &Path, depth: usize, minimum: u8) -> Result<Scan, String> {
    let dir = source_snapshot(source)?;
    let pdf = Pdf::extract(dir.path())?;
    let pages = pdf.pages()?;
    let mut scanner = Scanner {
        pdf: &pdf,
        frames: Vec::with_capacity(pages.len()),
        candidates: Candidates::default(),
        depth,
        skipped: 0,
    };
    for (i, info) in pages.iter().enumerate() {
        let object = info["object"].as_str().ok_or("无效的页面引用。")?;
        let page = pdf.object(object);
        let frame = scanner.frames.len();
        scanner.frames.push(Frame {
            page: i + 1,
            object: object.to_owned(),
            caller: None,
        });
        scanner.annotations(frame, page);
        let mut bounds = pdf.inherited(page, "/CropBox")?;
        if bounds.is_null() {
            bounds = pdf.inherited(page, "/MediaBox")?
        }
        let dimension = |axis: usize| {
            (pdf.resolve(&bounds[axis + 2]).as_f64().unwrap_or(0.)
                - pdf.resolve(&bounds[axis]).as_f64().unwrap_or(0.))
            .abs()
        };
        scanner.walk(frame, Style::default(), 0, [dimension(0), dimension(1)])?;
    }
    let notice = if scanner.skipped > 0 {
        format!(
            "有 {} 处嵌套内容达到扫描深度或循环引用，已保留。",
            scanner.skipped
        )
    } else {
        String::new()
    };
    Ok(Scan {
        pages: pages.len(),
        groups: scanner.candidates.finish(minimum),
        notice,
        source: source.to_owned(),
        frames: scanner.frames,
        proof: Mutex::new(None),
        dir,
    })
}

fn marked(name: &str) -> bool {
    name.contains("水印") || name.to_ascii_lowercase().contains("watermark")
}

fn layer_marked(pdf: &Pdf, layer: &Value) -> bool {
    let layer = pdf.resolve(layer);
    let named = |oc: &Value| {
        pdf.resolve(&pdf.resolve(oc)["/Name"])
            .as_str()
            .is_some_and(marked)
    };
    let groups = pdf.resolve(&layer["/OCGs"]);
    named(layer) || named(groups) || groups.as_array().is_some_and(|list| list.iter().any(named))
}

fn optional_content(pdf: &Pdf, dict: &Value, style: &mut Style) {
    if !dict["/OC"].is_null() {
        style.layer = true;
        style.layer_id = score::fingerprint(dict["/OC"].to_string().as_bytes());
        style.marked |= layer_marked(pdf, &dict["/OC"]);
    }
}

struct Scanner<'a> {
    pdf: &'a Pdf<'a>,
    frames: Vec<Frame>,
    candidates: Candidates,
    depth: usize,
    skipped: usize,
}

impl Scanner<'_> {
    fn annotations(&mut self, frame: usize, page: &Value) {
        let pdf = self.pdf;
        let Some(list) = pdf.resolve(&page["/Annots"]).as_array() else {
            return;
        };
        for (i, entry) in list.iter().enumerate() {
            let annot = pdf.resolve(entry);
            let kind = match annot["/Subtype"].as_str() {
                Some("/Watermark") => "水印批注",
                Some("/Stamp") => "图章批注",
                Some("/FreeText") => "文字批注",
                _ => continue,
            };
            let name = ["/Contents", "/Name", "/Subj"]
                .into_iter()
                .filter_map(|k| pdf.resolve(&annot[k]).as_str())
                .find(|v| !matches!(*v, "" | "u:"))
                .unwrap_or_else(|| entry.as_str().unwrap_or(""));
            let mut style = Style {
                alpha: pdf.resolve(&annot["/CA"]).as_f64().unwrap_or(1.),
                marked: annot["/Subtype"] == "/Watermark" || marked(name),
                invisible: annot["/F"].as_u64().unwrap_or(0) & 35 != 0,
                ..Style::default()
            };
            optional_content(pdf, annot, &mut style);
            let subject = Subject::Annotation(kind, name.trim_start_matches("u:").to_owned());
            self.candidates.add(
                subject,
                style,
                false,
                false,
                self.frames[frame].page,
                Hit {
                    frame,
                    location: Location::Annotation(i),
                },
            );
        }
    }

    fn walk(
        &mut self,
        frame: usize,
        initial: Style,
        level: usize,
        size: [f64; 2],
    ) -> Result<(), String> {
        let pdf = self.pdf;
        let page = self.frames[frame].page;
        let data = pdf.content(&self.frames[frame])?;
        let res = pdf.resources(&self.frames, frame)?;
        let states = pdf.resolve(&res["/ExtGState"]);
        let props = pdf.resolve(&res["/Properties"]);
        let objects = pdf.resolve(&res["/XObject"]);
        let drawings = content::parse(
            &data,
            initial,
            |name| {
                let gs = pdf.resolve(&states[name]);
                pdf.resolve(&gs["/ca"])
                    .as_f64()
                    .or_else(|| pdf.resolve(&gs["/CA"]).as_f64())
            },
            |name| layer_marked(pdf, &props[name]) || marked(name),
        )
        .map_err(|e| format!("第 {page} 页：{e}"))?;
        for draw in drawings {
            let mut style = draw.style;
            let mut mask = false;
            let mut location = Location::Paint(draw.range.clone());
            let subject = match draw.paint {
                Paint::Text(bytes) => Subject::Text(bytes),
                Paint::Inline => Subject::Inline(score::fingerprint(&data[draw.range])),
                Paint::Path => {
                    location = Location::Path(draw.range);
                    Subject::LayerPath(self.frames[frame].object.clone())
                }
                Paint::Do(name) => {
                    let Some(id) = objects[&name].as_str() else {
                        continue;
                    };
                    let dict = pdf.object(id);
                    optional_content(pdf, dict, &mut style);
                    style.marked |= marked(&name);
                    if document::is_form(dict) {
                        if level >= self.depth || self.is_ancestor(frame, id) {
                            self.skipped += 1;
                            continue;
                        }
                        let matrix = pdf.resolve(&dict["/Matrix"]);
                        if !matrix.is_null() {
                            let mut linear = [0.; 4];
                            for (i, n) in linear.iter_mut().enumerate() {
                                *n = pdf
                                    .resolve(&matrix[i])
                                    .as_f64()
                                    .ok_or("嵌套对象变换矩阵无效。")?;
                            }
                            style.matrix = content::concat(style.matrix, linear);
                        }
                        let child = self.frames.len();
                        self.frames.push(Frame {
                            page,
                            object: id.to_owned(),
                            caller: Some((frame, draw.range)),
                        });
                        self.walk(child, style, level + 1, size)?;
                        continue;
                    }
                    if dict["/Subtype"] != "/Image" {
                        continue;
                    }
                    mask = !dict["/SMask"].is_null() && dict["/SMask"] != "/None";
                    let [a, b, c, d] = style.matrix;
                    let area = size[0] * size[1];
                    Subject::Image(
                        id.to_owned(),
                        area > 0. && (a * d - b * c).abs() >= 0.9 * area,
                    )
                }
            };
            self.candidates.add(
                subject,
                style,
                mask,
                level != 0,
                page,
                Hit { frame, location },
            );
        }
        Ok(())
    }

    fn is_ancestor(&self, mut frame: usize, id: &str) -> bool {
        loop {
            if self.frames[frame].object == id {
                return true;
            }
            let Some((parent, _)) = &self.frames[frame].caller else {
                return false;
            };
            frame = *parent;
        }
    }
}

#[cfg(test)]
mod tests;
