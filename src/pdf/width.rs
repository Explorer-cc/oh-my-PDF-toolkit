use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    process::{Command, Output},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use tempfile::NamedTempFile;

use super::{page_ops::ensure_new, qpdf_command, source_snapshot};

const POINTS_PER_MM: f64 = 72.0 / 25.4;

#[derive(Clone, Copy)]
pub(crate) enum Target {
    Widest,
    Narrowest,
    Millimeters(f64),
    Height(f64),
    Paper {
        width: f64,
        height: f64,
        orientation: i32,
    },
}

pub(crate) fn mm(points: f64) -> String {
    let value = format!("{:.2}", points / POINTS_PER_MM);
    format!("{} 毫米", value.trim_end_matches('0').trim_end_matches('.'))
}

// Reopening a scaled PDF can round the two box edges independently.
fn same_width(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-7 * a.max(b)
}

// Keep only measurements in the tool draft, never the document object graph.
pub(crate) struct Widths {
    points: Vec<f64>,
    pub(crate) narrowest: f64,
    pub(crate) widest: f64,
}

impl Widths {
    pub(crate) fn len(&self) -> usize {
        self.points.len()
    }

    pub(crate) fn uniform(&self) -> bool {
        same_width(self.narrowest, self.widest)
    }

    pub(crate) fn target(&self, mode: Target) -> Result<f64, String> {
        match mode {
            Target::Widest => Ok(self.widest),
            Target::Narrowest => Ok(self.narrowest),
            Target::Height(n) | Target::Millimeters(n) if (1.0..=5080.0).contains(&n) => {
                Ok(n * POINTS_PER_MM)
            }
            Target::Paper { width, height, .. }
                if [width, height].iter().all(|v| (1.0..=5080.0).contains(v)) =>
            {
                Ok(width * POINTS_PER_MM)
            }
            _ => Err("请输入 1 到 5080 之间的毫米数，可带小数。".into()),
        }
    }

    pub(crate) fn changes(&self, target: f64) -> String {
        let mut grow = 0;
        let mut shrink = 0;
        for &width in &self.points {
            if same_width(width, target) {
                continue;
            }
            if width < target {
                grow += 1;
            } else {
                shrink += 1;
            }
        }
        if grow + shrink == 0 {
            return "所有页面都已等宽，无需缩放。".into();
        }
        let same = self.len() - grow - shrink;
        format!("放大 {grow} 页，缩小 {shrink} 页，{same} 页保持原尺寸。")
    }
}

fn check(result: &Output) -> Result<bool, String> {
    match result.status.code() {
        Some(0) => Ok(false),
        Some(3) => Ok(true),
        _ => Err(format!(
            "无法处理 PDF：{}",
            String::from_utf8_lossy(&result.stderr).trim()
        )),
    }
}

pub(crate) fn read_pdf(command: &mut Command) -> Result<Value, String> {
    let result = command
        .args([
            "--json=2",
            "--json-key=pages",
            "--json-key=qpdf",
            "--json-stream-data=none",
            "--decode-level=none",
        ])
        .output()
        .map_err(|e| format!("无法读取 PDF：{e}"))?;
    check(&result)?;
    serde_json::from_slice(&result.stdout).map_err(|e| format!("无法读取 PDF 页面信息：{e}"))
}

pub(crate) fn inspect(source: &Path) -> Result<Widths, String> {
    let mut command = qpdf_command()?;
    let path = std::path::absolute(source).map_err(|e| format!("无法读取输入文件：{e}"))?;
    #[cfg(windows)]
    let mut aliases = None;
    #[cfg(windows)]
    let path = super::windows_input(path, 0, &mut aliases, &mut command)
        .map_err(|e| format!("无法读取输入文件：{e}"))?;
    measurements(&read_pdf(command.arg(path))?)
}

pub(crate) struct Objects<'a>(pub(crate) &'a Value);

impl<'a> Objects<'a> {
    pub(crate) fn resolve(&self, value: &'a Value) -> &'a Value {
        match value.as_str() {
            Some(id) if id.ends_with(" R") => &self.0[format!("obj:{id}")]["value"],
            _ => value,
        }
    }

    pub(crate) fn inherited(&self, mut node: &'a Value, key: &str) -> Result<&'a Value, String> {
        // A page can inherit its boxes and rotation from different page tree nodes.
        for _ in 0..=self.0.as_object().map_or(0, Map::len) {
            let value = self.resolve(&node[key]);
            if !value.is_null() || node["/Parent"].is_null() {
                return Ok(value);
            }
            node = self.resolve(&node["/Parent"]);
        }
        Err("PDF 页面树存在循环引用。".into())
    }

    fn number(&self, value: &'a Value) -> Result<f64, String> {
        self.resolve(value)
            .as_f64()
            .ok_or_else(|| "页面坐标或尺寸无效。".into())
    }

    pub(crate) fn unit(&self, page: &'a Value) -> Result<f64, String> {
        if page["/UserUnit"].is_null() {
            return Ok(1.0);
        }
        let unit = self.number(&page["/UserUnit"])?;
        if unit <= 0.0 {
            return Err("页面单位必须大于零。".into());
        }
        Ok(unit)
    }

    pub(crate) fn bounds(&self, value: &'a Value) -> Result<[f64; 4], String> {
        let [x1, y1, x2, y2] = value.as_array().map(Vec::as_slice).unwrap_or_default() else {
            return Err("缺少有效的页面边界。".into());
        };
        let (x1, y1, x2, y2) = (
            self.number(x1)?,
            self.number(y1)?,
            self.number(x2)?,
            self.number(y2)?,
        );
        Ok([x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)])
    }

    pub(crate) fn geometry(&self, page: &'a Value) -> Result<([f64; 4], usize), String> {
        let mut area = self.bounds(self.inherited(page, "/MediaBox")?)?;
        let crop = self.inherited(page, "/CropBox")?;
        if !crop.is_null() {
            let crop = self.bounds(crop)?;
            for axis in 0..2 {
                area[axis] = area[axis].max(crop[axis]);
                area[axis + 2] = area[axis + 2].min(crop[axis + 2]);
            }
        }
        let rotate = self.inherited(page, "/Rotate")?;
        let rotation = if rotate.is_null() {
            0.0
        } else {
            self.number(rotate)?
        };
        if rotation % 90.0 != 0.0 {
            return Err("页面旋转角度必须是 90 度的整数倍。".into());
        }
        let axis = usize::from(rotation % 180.0 != 0.0);
        let width = (area[axis + 2] - area[axis]) * self.unit(page)?;
        if area[2] <= area[0] || area[3] <= area[1] || !width.is_finite() || width <= 0.0 {
            return Err("页面没有有效的可见区域。".into());
        }
        Ok((area, axis))
    }

    fn scaled(&self, coords: &'a Value, scale: f64) -> Result<Value, String> {
        let coords = self.resolve(coords).as_array().ok_or("页面坐标无效。")?;
        coords
            .iter()
            .map(|v| {
                let n = self.number(v)? * scale;
                if !n.is_finite() {
                    return Err("缩放后的页面尺寸过大。".into());
                }
                Ok(Value::from(n))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array)
    }

    pub(crate) fn annotations(
        &self,
        page: &'a Value,
        updated: &mut Value,
        scale: f64,
        patch: &mut Map<String, Value>,
    ) -> Result<(), String> {
        let Some(annots) = self.resolve(&page["/Annots"]).as_array() else {
            return Ok(());
        };
        let mut entries = Vec::with_capacity(annots.len());
        for entry in annots {
            let original = self.resolve(entry);
            if !original.is_object() {
                entries.push(entry.clone());
                continue;
            }
            let mut annot = original.clone();
            for key in ["/Rect", "/QuadPoints", "/L", "/Vertices", "/CL", "/RD"] {
                if !original[key].is_null() {
                    annot[key] = self.scaled(&original[key], scale)?;
                }
            }
            if let Some(lines) = self.resolve(&original["/InkList"]).as_array() {
                annot["/InkList"] = Value::Array(
                    lines
                        .iter()
                        .map(|line| self.scaled(line, scale))
                        .collect::<Result<_, _>>()?,
                );
            }
            // Keep indirect identities so form fields and popups still point to the same annotation.
            if let Some(id) = entry.as_str() {
                patch.insert(format!("obj:{id}"), object(annot));
                entries.push(entry.clone());
            } else {
                entries.push(annot);
            }
        }
        updated["/Annots"] = Value::Array(entries);
        Ok(())
    }
}

pub(crate) fn pages(pdf: &Value) -> Result<&[Value], String> {
    pdf["pages"]
        .as_array()
        .filter(|pages| !pages.is_empty())
        .map(Vec::as_slice)
        .ok_or_else(|| "PDF 中没有可处理的页面。".into())
}

fn measurements(pdf: &Value) -> Result<Widths, String> {
    let objects = Objects(&pdf["qpdf"][1]);
    let pages = pages(pdf)?;
    let mut widths = Widths {
        points: Vec::with_capacity(pages.len()),
        narrowest: f64::INFINITY,
        widest: 0.0,
    };
    for (index, info) in pages.iter().enumerate() {
        let page = objects.resolve(&info["object"]);
        let (area, axis) = objects
            .geometry(page)
            .map_err(|e| format!("第 {} 页：{e}", index + 1))?;
        let width = (area[axis + 2] - area[axis]) * objects.unit(page)?;
        widths.points.push(width);
        widths.narrowest = widths.narrowest.min(width);
        widths.widest = widths.widest.max(width);
    }
    Ok(widths)
}

pub(crate) fn object(value: Value) -> Value {
    Value::Object(Map::from_iter([("value".into(), value)]))
}

pub(crate) fn stream(data: &str) -> Value {
    json!({"stream": {"dict": {}, "data": STANDARD.encode(data)}})
}

fn patch(pdf: &Value, widths: &Widths, target: f64, mode: Target) -> Result<Option<Value>, String> {
    let header = &pdf["qpdf"][0];
    let objects = Objects(&pdf["qpdf"][1]);
    let mut changes = Map::new();
    let end_id = header["maxobjectid"]
        .as_u64()
        .ok_or("无法分配 PDF 对象编号。")?
        + 1;
    let end = format!("{end_id} 0 R");
    let mut next = end_id;
    for (info, &width) in pages(pdf)?.iter().zip(&widths.points) {
        let id = info["object"].as_str().ok_or("缺少 PDF 页面编号。")?;
        let page = objects.resolve(&info["object"]);
        let unit = objects.unit(page)?;
        let (area, axis) = objects.geometry(page)?;
        let height = (area[3 - axis] - area[1 - axis]) * unit;
        let (ratio, paper) = match mode {
            Target::Height(_) => (target / height, None),
            Target::Paper {
                height: h,
                orientation,
                ..
            } => {
                let mut size = [target, h * POINTS_PER_MM];
                let landscape = match orientation {
                    1 => false,
                    2 => true,
                    _ => width > height,
                };
                if (size[0] > size[1]) != landscape {
                    size.swap(0, 1);
                }
                let ratio = (size[0] / width).min(size[1] / height);
                if axis == 1 {
                    size.swap(0, 1);
                }
                (ratio, Some(size))
            }
            _ => (target / width, None),
        };
        if paper.is_none() && same_width(ratio, 1.) && unit == 1.0 {
            continue;
        }
        // Normalize UserUnit to points. Scaling the box origins as well as the content
        // keeps offset crops aligned, including on rotated pages.
        let scale = ratio * unit;
        let mut updated = page.clone();
        updated
            .as_object_mut()
            .ok_or("无法读取 PDF 页面字典。")?
            .remove("/UserUnit");
        for key in ["/MediaBox", "/CropBox", "/BleedBox", "/TrimBox", "/ArtBox"] {
            let value = if matches!(key, "/MediaBox" | "/CropBox") {
                objects.inherited(page, key)?
            } else {
                &page[key]
            };
            if !value.is_null() {
                updated[key] = objects.scaled(value, scale)?;
            }
        }
        // Expand boxes about the visible center, preserving the annotation coordinates.
        let mut clip = String::new();
        if let Some([w, h]) = paper {
            let cx = (area[0] + area[2]) * scale / 2.;
            let cy = (area[1] + area[3]) * scale / 2.;
            let bounds = json!([cx - w / 2., cy - h / 2., cx + w / 2., cy + h / 2.]);
            for key in ["/MediaBox", "/CropBox", "/TrimBox", "/BleedBox", "/ArtBox"] {
                if matches!(key, "/MediaBox" | "/CropBox") || !updated[key].is_null() {
                    updated[key] = bounds.clone();
                }
            }
            clip = format!(
                "{} {} {} {} re W n\n",
                area[0],
                area[1],
                area[2] - area[0],
                area[3] - area[1]
            );
        }
        objects.annotations(page, &mut updated, scale, &mut changes)?;
        // Wrap the whole contents array once. Original streams may be shared across pages.
        if let Some(contents) = info["contents"]
            .as_array()
            .filter(|items| !items.is_empty())
        {
            if next == end_id {
                changes.insert(format!("obj:{end}"), stream("\nQ\n"));
            }
            next += 1;
            let start = format!("{next} 0 R");
            changes.insert(
                format!("obj:{start}"),
                stream(&format!("q\n{scale} 0 0 {scale} 0 0 cm\n{clip}")),
            );
            let mut wrapped = Vec::with_capacity(contents.len() + 2);
            wrapped.push(Value::String(start));
            wrapped.extend_from_slice(contents);
            wrapped.push(Value::String(end.clone()));
            updated["/Contents"] = Value::Array(wrapped);
        }
        changes.insert(format!("obj:{id}"), object(updated));
    }
    if changes.is_empty() {
        return Ok(None);
    }
    let mut update = json!({"qpdf": [header, null]});
    update["qpdf"][1] = Value::Object(changes);
    Ok(Some(update))
}

pub(crate) fn rewrite(dir: &Path, update: Value, file: File) -> Result<Option<String>, String> {
    let mut writer = BufWriter::new(
        File::create_new(dir.join("update.json")).map_err(|e| format!("无法创建临时文件：{e}"))?,
    );
    serde_json::to_writer(&mut writer, &update).map_err(|e| format!("无法写入页面信息：{e}"))?;
    writer
        .flush()
        .map_err(|e| format!("无法写入页面信息：{e}"))?;
    drop(writer);
    drop(update);
    let result = qpdf_command()?
        .current_dir(dir)
        .args(["source.pdf", "--update-from-json=update.json", "-"])
        .stdout(file)
        .output()
        .map_err(|e| format!("无法保存 PDF：{e}"))?;
    Ok(check(&result)?.then(|| String::from_utf8_lossy(&result.stderr).trim().to_owned()))
}

pub(crate) fn execute(source: &Path, output: &Path, mode: Target) -> Result<String, String> {
    ensure_new(output, source)?;
    let dir = source_snapshot(source)?;
    let mut command = qpdf_command()?;
    let pdf = read_pdf(command.current_dir(dir.path()).arg("source.pdf"))?;
    let widths = measurements(&pdf)?;
    let target = widths.target(mode)?;
    let update = patch(&pdf, &widths, target, mode)?;
    drop(pdf);
    let staged = NamedTempFile::new_in(output.parent().unwrap_or(Path::new(".")))
        .map_err(|e| format!("无法创建输出文件：{e}"))?;
    let mut file = staged
        .as_file()
        .try_clone()
        .map_err(|e| format!("无法写入输出文件：{e}"))?;
    let warning = if let Some(update) = update {
        rewrite(dir.path(), update, file)?
    } else {
        // An already uniform document can be saved byte for byte, including signatures.
        File::open(dir.path().join("source.pdf"))
            .and_then(|mut input| std::io::copy(&mut input, &mut file))
            .map_err(|e| format!("无法另存 PDF：{e}"))?;
        None
    };
    staged
        .persist_noclobber(output)
        .map_err(|e| format!("无法另存为新文件：{}", e.error))?;
    let mut message = match mode {
        Target::Height(_) => format!("已保存 {} 页，页高为 {}。", widths.len(), mm(target)),
        Target::Paper { .. } => format!("已按指定纸张等比居中保存 {} 页。", widths.len()),
        _ => format!(
            "已保存 {} 页，页宽为 {}。{}",
            widths.len(),
            mm(target),
            widths.changes(target)
        ),
    };
    if let Some(warning) = warning {
        message.push_str("\nqpdf 警告：");
        message.push_str(&warning);
    }
    Ok(message)
}

#[cfg(test)]
#[path = "width_tests.rs"]
mod tests;
