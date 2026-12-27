use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

mod lexer;
use lexer::{Scanner, name};

const IDENTITY: [f64; 4] = [1., 0., 0., 1.];

#[derive(Clone, Copy, Debug)]
pub(super) struct Style {
    pub matrix: [f64; 4],
    pub alpha: f64,
    pub colored: bool,
    pub artifact: bool,
    pub layer: bool,
    pub layer_id: u64,
    pub font_id: u64,
    pub marked: bool,
    pub invisible: bool,
    pub size: f64,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            matrix: IDENTITY,
            alpha: 1.,
            colored: false,
            artifact: false,
            layer: false,
            layer_id: 0,
            font_id: 0,
            marked: false,
            invisible: false,
            size: 0.,
        }
    }
}

#[derive(Debug)]
pub(super) enum Paint {
    Text(Vec<u8>),
    Do(String),
    Inline,
    Path,
}

#[derive(Debug)]
pub(super) struct Draw {
    pub range: Range<usize>,
    pub paint: Paint,
    pub style: Style,
}

pub(super) fn concat(parent: [f64; 4], local: [f64; 4]) -> [f64; 4] {
    let [a, b, c, d] = parent;
    let [x, y, u, v] = local;
    [a * x + c * y, b * x + d * y, a * u + c * v, b * u + d * v]
}

fn id(value: &(impl Hash + ?Sized)) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

fn number(raw: &[u8]) -> Result<f64, String> {
    std::str::from_utf8(raw)
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .ok_or_else(|| "PDF 绘图指令中的数字无效".into())
}

fn matrix(args: &[&[u8]]) -> Result<[f64; 4], String> {
    let [a, b, c, d, x, y] = args else {
        return Err("PDF 变换矩阵不完整".into());
    };
    number(x)?;
    number(y)?;
    Ok([number(a)?, number(b)?, number(c)?, number(d)?])
}

fn colored(args: &[&[u8]]) -> Result<bool, String> {
    if args.last().is_some_and(|v| v.starts_with(b"/")) {
        return Ok(false);
    }
    Ok(match args {
        [gray] => number(gray)? > 0.,
        [r, g, b] => number(r)? > 0. || number(g)? > 0. || number(b)? > 0.,
        [c, m, y, k] => number(k)? < 1. && (number(c)? < 1. || number(m)? < 1. || number(y)? < 1.),
        _ => false,
    })
}

// Marked content nests independently of the graphics-state stack (q/Q).
#[derive(Clone, Copy, Default)]
struct Marks {
    artifact: bool,
    marked: bool,
    layer: bool,
    layer_id: u64,
}

impl Marks {
    fn enter(
        &mut self,
        scan: &Scanner<'_>,
        watermark_layer: &impl Fn(&str) -> bool,
    ) -> Result<(), String> {
        let tag = name(scan.args.first().ok_or("PDF 内容标记缺少标签")?)?;
        self.artifact |= tag == "/Artifact";
        self.marked |= tag == "/Watermark" || scan.watermark;
        let property = scan.args.get(1).copied().unwrap_or_default();
        let resource = property
            .starts_with(b"/")
            .then(|| name(property))
            .transpose()?;
        self.marked |= resource.as_deref() == Some("/Watermark");
        if tag == "/OC" {
            self.layer = true;
            self.layer_id = if let Some(key) = resource {
                self.marked |= watermark_layer(&key);
                id(&*key)
            } else {
                id(property)
            };
        }
        Ok(())
    }

    fn apply(self, mut style: Style) -> Style {
        style.artifact |= self.artifact;
        style.marked |= self.marked;
        if self.layer {
            style.layer = true;
            style.layer_id = self.layer_id;
        }
        style
    }
}

#[derive(Clone, Copy)]
struct Graphics {
    base: Style,
    stroke: bool,
    font_size: f64,
    mode: u8,
}

impl Graphics {
    fn text(&self, marks: Marks, tm: [f64; 4]) -> Style {
        let mut style = marks.apply(self.base);
        style.matrix = concat(style.matrix, tm);
        style.size = self.font_size * style.matrix[2].hypot(style.matrix[3]);
        style.invisible |= self.mode == 3;
        if self.mode == 1 {
            style.colored = self.stroke;
        }
        if self.mode == 2 {
            style.colored |= self.stroke;
        }
        style
    }
}

struct Run {
    range: Range<usize>,
    bytes: Vec<u8>,
    style: Style,
    moves_line: bool,
    spacing_scope: Option<usize>,
}

#[derive(Default)]
struct Text {
    matrix: Option<[f64; 4]>,
    run: Option<Run>,
    adjacent: bool,
    spacing: Option<(usize, usize)>, // Draw index and q depth of a double quote.
}

impl Text {
    // Tj/TJ advance only the text matrix. Relative line moves start from the
    // line matrix, which ' and " also change. Only Tm or ET cancels both.
    fn finish_line(&mut self, absolute: bool, draws: &mut Vec<Draw>) {
        let Some(run) = self.run.take() else {
            return;
        };
        if run.bytes.is_empty() || (run.moves_line && !absolute) {
            return;
        }
        if let Some(scope) = run.spacing_scope {
            self.spacing = Some((draws.len(), scope));
        }
        draws.push(Draw {
            range: run.range,
            paint: Paint::Text(run.bytes),
            style: run.style,
        });
    }

    // A double quote also sets Tw and Tc, even across BT/ET. Preserve it if
    // later text or a Form can consume those settings before Q restores them.
    fn uses_spacing(&mut self, draws: &mut Vec<Draw>) {
        if let Some((index, _)) = self.spacing.take() {
            draws.remove(index);
        }
    }

    fn show(
        &mut self,
        op: &[u8],
        scan: &mut Scanner<'_>,
        style: Style,
        depth: usize,
    ) -> Result<(), String> {
        let string =
            |s: &[u8]| s.starts_with(b"(") || (s.starts_with(b"<") && !s.starts_with(b"<<"));
        match (op, scan.args.as_slice()) {
            (b"Tj" | b"'", [s]) if string(s) => {}
            (b"TJ", [a]) if a.starts_with(b"[") => {}
            (b"\"", [word, ch, s]) if string(s) => {
                number(word)?;
                number(ch)?;
            }
            _ => return Err("PDF 文字绘制指令的参数无效".into()),
        }
        if self.adjacent
            && let Some(run) = &mut self.run
        {
            run.range.end = scan.range.end;
            run.bytes.append(&mut scan.text);
        } else {
            // An intervening style/markup change cannot be deleted. Keep the
            // earlier text in place: the suffix still depends on its advance.
            self.run = Some(Run {
                range: scan.range.clone(),
                bytes: std::mem::take(&mut scan.text),
                style,
                moves_line: matches!(op, b"'" | b"\""),
                spacing_scope: (op == b"\"").then_some(depth),
            });
        }
        Ok(())
    }
}

pub(super) fn parse(
    data: &[u8],
    initial: Style,
    alpha: impl Fn(&str) -> Option<f64>,
    watermark_layer: impl Fn(&str) -> bool,
) -> Result<Vec<Draw>, String> {
    let mut scan = Scanner::new(data);
    let mut graphics = Graphics {
        base: Style {
            size: 0.,
            ..initial
        },
        stroke: initial.colored,
        font_size: 0.,
        mode: 0,
    };
    let mut saved = Vec::new();
    let mut marks = Marks::default();
    let mut marked = Vec::new();
    let mut text = Text::default();
    let mut draws = Vec::new();
    while let Some(op) = scan.next()? {
        let args = scan.args.as_slice();
        let show = matches!(op, b"Tj" | b"TJ" | b"'" | b"\"");
        match op {
            b"q" => {
                if saved.len() >= 1024 {
                    return Err("PDF 图形状态嵌套过深".into());
                }
                saved.push(graphics);
            }
            b"Q" => {
                if text.spacing.is_some_and(|(_, depth)| depth == saved.len()) {
                    text.spacing = None;
                }
                graphics = saved.pop().ok_or("PDF 图形状态缺少起始标记 q")?;
            }
            b"cm" => graphics.base.matrix = concat(graphics.base.matrix, matrix(args)?),
            b"gs" => {
                let key = name(args.first().ok_or("PDF 图形状态缺少资源名")?)?;
                if let Some(value) = alpha(&key) {
                    graphics.base.alpha = value;
                }
            }
            b"g" | b"rg" | b"k" | b"sc" | b"scn" => graphics.base.colored = colored(args)?,
            b"G" | b"RG" | b"K" | b"SC" | b"SCN" => graphics.stroke = colored(args)?,
            b"cs" => graphics.base.colored = false,
            b"CS" => graphics.stroke = false,
            b"BMC" | b"BDC" => {
                if marked.len() >= 1024 {
                    return Err("PDF 内容标记嵌套过深".into());
                }
                marked.push(marks);
                marks.enter(&scan, &watermark_layer)?;
            }
            b"EMC" => marks = marked.pop().ok_or("PDF 内容标记缺少 BMC 或 BDC")?,
            b"BT" => {
                if text.matrix.is_some() {
                    return Err("PDF 文字对象重复开始".into());
                }
                text.matrix = Some(IDENTITY);
            }
            b"ET" | b"Tm" => {
                if text.matrix.is_none() {
                    return Err("PDF 文字对象缺少 BT".into());
                }
                text.finish_line(true, &mut draws);
                text.matrix = if op == b"Tm" {
                    Some(matrix(args)?)
                } else {
                    None
                };
            }
            b"Td" | b"TD" => {
                let [x, y] = args else {
                    return Err("PDF 文字定位指令缺少坐标".into());
                };
                number(x)?;
                number(y)?;
                text.finish_line(false, &mut draws);
            }
            b"T*" => text.finish_line(false, &mut draws),
            b"Tf" => {
                let [font, size] = args else {
                    return Err("PDF 字体指令缺少字体或字号".into());
                };
                graphics.base.font_id = id(&*name(font)?);
                graphics.font_size = number(size)?.abs();
            }
            b"Tr" => {
                let [mode] = args else {
                    return Err("PDF 文字渲染模式的参数无效".into());
                };
                let mode = number(mode)?;
                if !(0.0..=7.0).contains(&mode) || mode.fract() != 0. {
                    return Err("PDF 文字渲染模式无效".into());
                }
                graphics.mode = mode as u8;
            }
            _ if show => {
                if matches!(op, b"'" | b"\"") {
                    text.finish_line(false, &mut draws);
                }
                text.uses_spacing(&mut draws);
                let tm = text.matrix.ok_or("PDF 文字绘制指令缺少 BT")?;
                if graphics.mode >= 4 {
                    // Never delete clipping glyphs or their positioning prefix.
                    text.run = None;
                } else {
                    text.show(op, &mut scan, graphics.text(marks, tm), saved.len())?;
                }
            }
            b"Do" | b"BI" => {
                // Some producers interleave graphics inside BT. Do not carry a
                // pending text range across a separate paint or a Form call.
                text.run = None;
                let paint = if op == b"Do" {
                    let [key] = args else {
                        return Err("PDF 对象绘制指令缺少资源名".into());
                    };
                    text.uses_spacing(&mut draws);
                    Paint::Do(name(key)?.into_owned())
                } else {
                    Paint::Inline
                };
                draws.push(Draw {
                    range: scan.range.clone(),
                    paint,
                    style: marks.apply(graphics.base),
                });
            }
            b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" => {
                text.run = None;
                let mut style = marks.apply(graphics.base);
                if style.layer || style.marked {
                    if matches!(op, b"S" | b"s") {
                        style.colored = graphics.stroke;
                    }
                    if matches!(op, b"B" | b"B*" | b"b" | b"b*") {
                        style.colored |= graphics.stroke;
                    }
                    draws.push(Draw {
                        range: scan.range.end - op.len()..scan.range.end,
                        paint: Paint::Path,
                        style,
                    });
                }
            }
            _ => {}
        }
        text.adjacent = show;
    }
    if text.matrix.is_some() || !saved.is_empty() || !marked.is_empty() {
        return Err("PDF 内容流中的文字、图形或内容标记没有配对".into());
    }
    Ok(draws)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(data: &[u8]) -> Vec<Draw> {
        parse(data, Style::default(), |_| None, |_| false).unwrap()
    }

    fn bytes(draw: &Draw) -> &[u8] {
        let Paint::Text(bytes) = &draw.paint else {
            panic!("{draw:?}")
        };
        bytes
    }

    #[test]
    fn nested_objects_comments_and_escapes_never_start_operators() {
        let data = b"/Span << /Alt (fake /Watermark) /More [<41> << /X (/Bad Do) >>] >> BDC\n\
            BT [(a(b)\\)\\101\\\r\n) -5 <42 4>] TJ % /Bad Do\n(\\n\\\\) Tj ET EMC";
        let draws = scan(data);
        assert_eq!(draws.len(), 1);
        assert_eq!(bytes(&draws[0]), b"a(b))AB@\n\\");
        assert!(!draws[0].style.marked);
        assert_eq!(
            &data[draws[0].range.clone()],
            b"[(a(b)\\)\\101\\\r\n) -5 <42 4>] TJ % /Bad Do\n(\\n\\\\) Tj"
        );
    }

    #[test]
    fn graphics_and_marked_content_restore_independently() {
        let data = b"q 2 0 0 3 5 6 cm /G#31 gs .8 g /OC /La#79er BDC\n\
            BT /F1 12 Tf 0 1 -2 0 0 0 Tm (A) Tj ET Q /Im#20A Do EMC /ImB Do";
        let draws = parse(
            data,
            Style::default(),
            |s| (s == "/G1").then_some(0.25),
            |s| s == "/Layer",
        )
        .unwrap();
        let s = draws[0].style;
        assert_eq!(s.matrix, [0., 3., -4., 0.]);
        assert_eq!((s.size, s.alpha), (48., 0.25));
        assert!(s.colored && s.layer && s.marked);
        assert!(matches!(&draws[1].paint, Paint::Do(key) if key == "/Im A"));
        assert_eq!(draws[1].style.layer_id, s.layer_id);
        assert_eq!((draws[1].style.alpha, draws[1].style.size), (1., 0.));
        assert!(!draws[2].style.layer && !draws[2].style.marked);
    }

    #[test]
    fn dependent_prefixes_and_text_clips_cannot_be_removed() {
        let data = b"BT /F1 20 Tf (prefix) Tj /F2 10 Tf (body) Tj 0 -12 Td\n\
            (offset) Tj 4 Tr (clip) Tj 7 Tr (clip) Tj 0 -12 TD 3 Tr (ocr) Tj ET";
        let draws = scan(data);
        assert_eq!(draws.len(), 2);
        assert_eq!(bytes(&draws[0]), b"body");
        assert_eq!(&data[draws[0].range.clone()], b"(body) Tj");
        assert!(draws[1].style.invisible);
    }

    #[test]
    fn interleaved_paints_cannot_capture_a_positioning_prefix() {
        let data = b"BT (prefix) Tj /Logo Do (suffix) Tj ET";
        let draws = scan(data);
        assert_eq!(draws.len(), 2);
        assert_eq!(&data[draws[0].range.clone()], b"/Logo Do");
        assert_eq!(&data[draws[1].range.clone()], b"(suffix) Tj");
    }

    #[test]
    fn quote_ranges_preserve_line_moves_and_persistent_spacing() {
        let data = b"BT (keep) ' (last) ' ET BT 1 2 (keep spacing) \" ET\n\
            q BT 4 5 (safe) \" ( tail) Tj ET Q BT (body) Tj ET";
        let draws = scan(data);
        assert_eq!(draws.len(), 3);
        assert_eq!(&data[draws[0].range.clone()], b"(last) '");
        assert_eq!(&data[draws[1].range.clone()], b"4 5 (safe) \" ( tail) Tj");
        assert_eq!(bytes(&draws[2]), b"body");
    }

    #[test]
    fn only_marked_path_operators_are_replaced_not_the_path_or_clip() {
        let data = b"/Artifact BMC 0 0 m 1 1 l S EMC /OC /A BDC 0 0 1 1 re W* f*\n\
            /OC /B BDC 0 0 m 1 1 l s EMC B EMC /Artifact <</Subtype/Watermark>> BDC b* EMC f";
        let draws = scan(data);
        let ops: Vec<_> = draws.iter().map(|d| &data[d.range.clone()]).collect();
        assert_eq!(ops, [b"f*".as_slice(), b"s", b"B", b"b*"]);
        assert_ne!(draws[0].style.layer_id, draws[1].style.layer_id);
        assert_eq!(draws[0].style.layer_id, draws[2].style.layer_id);
        assert!(draws[3].style.artifact && draws[3].style.marked);
    }

    #[test]
    fn pixel_bytes_can_contain_a_delimited_ei_and_fake_paints() {
        let data = b"q BI /W 12 /H 1 /CS /G /BPC 8 ID  EI /Fake Do EI Q /Real Do";
        let draws = scan(data);
        assert_eq!(draws.len(), 2);
        assert!(matches!(draws[0].paint, Paint::Inline));
        assert_eq!(
            &data[draws[0].range.clone()],
            b"BI /W 12 /H 1 /CS /G /BPC 8 ID  EI /Fake Do EI"
        );
        assert!(matches!(&draws[1].paint, Paint::Do(key) if key == "/Real"));
    }

    #[test]
    fn ambiguous_or_truncated_payloads_never_yield_partial_ranges() {
        for data in [
            b"/Good Do BI /F /Fl ID x EI /Bad Do EI".as_slice(),
            b"BI /W 6 /H 1 /BPC 8 /CS /RGB ID x EI /Bad Do",
            b"BT [(broken) <ab> ET",
            b"BT (broken\\) Tj ET",
            b"/Span << /Alt (text) BDC /Bad Do",
        ] {
            assert!(parse(data, Style::default(), |_| None, |_| false).is_err());
        }
    }
}
