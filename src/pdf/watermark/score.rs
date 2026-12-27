use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

use super::{Group, Hit, content::Style};

#[derive(Hash, PartialEq, Eq)]
pub(super) enum Subject {
    Text(Vec<u8>),
    Image(String, bool),
    Inline(u64),
    LayerPath(String),
    Annotation(&'static str, String),
}

pub(super) fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    hash.finish()
}

fn sample(bytes: &[u8]) -> String {
    let text = if let Some(utf16) = bytes.strip_prefix(&[0xfe, 0xff]) {
        char::decode_utf16(
            utf16
                .as_chunks::<2>().0.iter().copied().map(u16::from_be_bytes),
        )
        .map(|c| c.unwrap_or('�'))
        .take(36)
        .collect::<String>()
    } else if let Ok(s) = std::str::from_utf8(bytes)
        && !s.chars().any(char::is_control)
    {
        s.chars().take(36).collect()
    } else {
        // Character codes in a subset font are not necessarily Unicode.
        return bytes.iter().take(8).map(|b| format!("{b:02X}")).collect();
    };
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

// Keep differently styled uses of the same string or resource separate. Position is
// deliberately absent: a tiled watermark moves between otherwise identical calls.
#[derive(Hash, PartialEq, Eq)]
struct Key {
    subject: Subject,
    font: u64,
    layer_id: u64,
    size: u32,
    angle: i16,
    alpha: u8,
    colored: bool,
    artifact: bool,
    invisible: bool,
    layer: bool,
    marked: bool,
    nested: bool,
    mask: bool,
}

#[derive(Default)]
pub(super) struct Candidates {
    entries: HashMap<Key, Group>,
    sizes: [usize; 24],
}

impl Candidates {
    pub fn add(
        &mut self,
        subject: Subject,
        style: Style,
        mask: bool,
        nested: bool,
        page: usize,
        hit: Hit,
    ) {
        let text = matches!(subject, Subject::Text(_));
        if text && !style.invisible && !style.marked && (5.0..24.0).contains(&style.size) {
            self.sizes[style.size as usize] += 1;
        }
        let key = Key {
            subject,
            font: if text { style.font_id } else { 0 },
            layer_id: style.layer_id,
            size: (style.size * 10.).round() as u32,
            angle: style.matrix[1].atan2(style.matrix[0]).to_degrees().round() as i16,
            alpha: (style.alpha * 100.).round() as u8,
            colored: text && style.colored,
            artifact: style.artifact,
            invisible: style.invisible || style.alpha == 0.,
            layer: style.layer,
            marked: style.marked,
            nested,
            mask,
        };
        let group = self.entries.entry(key).or_default();
        if group.pages.last() != Some(&page) {
            group.pages.push(page)
        }
        group.occurrences += 1;
        group.hits.push(hit);
    }

    pub fn finish(self, minimum: u8) -> Vec<Group> {
        let body = self
            .sizes
            .iter()
            .enumerate()
            .filter(|(_, n)| **n > 0)
            .max_by_key(|(_, n)| **n)
            .map_or(12, |(size, _)| size as u32);
        let mut groups = Vec::new();
        for (key, mut group) in self.entries {
            key.score(&mut group, (body * 18).max(240));
            if group.score >= minimum {
                groups.push(group);
            }
        }
        groups.sort_by_key(|g| {
            (
                std::cmp::Reverse(g.score),
                g.hits[0].frame,
                g.hits[0].location.order(),
            )
        });
        groups
    }
}

impl Key {
    fn score(&self, group: &mut Group, large_size: u32) {
        let text = matches!(self.subject, Subject::Text(_));
        let annotation = matches!(self.subject, Subject::Annotation(..));
        let large = text && self.size >= large_size;
        let translucent = self.alpha > 0 && self.alpha < 100;
        let rotated = self.angle != 0;
        let tiled = group.occurrences > group.pages.len();
        let mut reasons = Vec::new();
        let mut add = |points, reason| {
            group.score += points;
            reasons.push(reason);
        };
        if large {
            add(2, "大字号");
        }
        if translucent {
            add(3, "半透明");
        } else if self.mask {
            add(2, "透明蒙版");
        }
        if self.colored {
            add(1, "非黑色");
        }
        if rotated {
            add(2, "旋转");
        }
        if self.invisible {
            add(1, "不可见");
        }
        if self.artifact {
            add(2, "Artifact");
        }
        if tiled {
            add(2, "页内重复");
        }
        if group.pages.len() > 1 {
            add(1, "跨页重复");
        }
        if self.marked {
            add(5, "水印标记");
        } else if self.layer {
            add(2, "可选图层");
        }
        if annotation {
            add(2, "批注");
        }
        if matches!(self.subject, Subject::Image(_, false) | Subject::Inline(_)) {
            add(1, "独立图片");
        }
        if group.score == 0 {
            return;
        }
        // A repeated logo, header, stamp or hidden OCR layer is not consent to remove it.
        group.recommended = !self.invisible
            && (self.marked
                || (!annotation
                    && group.score >= 5
                    && translucent
                    && (rotated || large || self.artifact)));
        if self.nested {
            reasons.push("嵌套对象");
        }
        group.reasons = reasons.join("、");
        group.title = match &self.subject {
            Subject::Text(bytes) => format!("文字 · {}", sample(bytes)),
            Subject::Image(id, full) => format!(
                "{} · {}",
                if *full { "整页图片" } else { "图片" },
                id.trim_end_matches(" R")
            ),
            Subject::Inline(_) => "内联图片".into(),
            Subject::LayerPath(_) => "图层绘图".into(),
            Subject::Annotation(kind, title) if title.is_empty() => kind.to_string(),
            Subject::Annotation(kind, title) => format!("{kind} · {}", sample(title.as_bytes())),
        };
    }
}
