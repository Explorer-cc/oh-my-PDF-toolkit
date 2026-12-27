use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{self, BufWriter, Write},
    ops::Range,
    path::Path,
    process::Stdio,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use tempfile::NamedTempFile;

use super::{Location, Scan, document::Pdf, qpdf_command};
use crate::pdf::{
    page_ops::{ensure_new, page_count},
    render::Document,
};

#[derive(Default)]
struct Edits {
    replacements: Vec<(Range<usize>, String)>,
    forms: Vec<(String, String)>,
    annotations: HashSet<usize>,
}

struct Patch {
    objects: Map<String, Value>,
    next: u64,
}

impl Patch {
    fn stream(&mut self, mut dict: Value, data: &[u8]) -> String {
        let id = format!("{} 0 R", self.next);
        self.next += 1;
        if let Some(map) = dict.as_object_mut() {
            for key in ["/Length", "/Filter", "/DecodeParms"] {
                map.remove(key);
            }
        }
        let mut entry = json!({"stream": {}});
        entry["stream"]["dict"] = dict;
        entry["stream"]["data"] = Value::String(STANDARD.encode(data));
        self.objects.insert(format!("obj:{id}"), entry);
        id
    }
}

impl Edits {
    fn apply(&mut self, data: &[u8]) -> Result<Vec<u8>, String> {
        self.replacements
            .sort_unstable_by_key(|(span, _)| span.start);
        let mut result = Vec::with_capacity(data.len());
        let mut cursor = 0;
        for (span, replacement) in &self.replacements {
            if span.end > data.len() || span.start < cursor {
                return Err("绘图范围冲突，请重新扫描。".into());
            }
            result.extend_from_slice(&data[cursor..span.start]);
            result.push(b' ');
            result.extend_from_slice(replacement.as_bytes());
            result.push(b' ');
            cursor = span.end;
        }
        result.extend_from_slice(&data[cursor..]);
        Ok(result)
    }

    fn remove_annotations(&self, pdf: &Pdf, page: &mut Value) -> Result<(), String> {
        let items = pdf
            .resolve(&page["/Annots"])
            .as_array()
            .ok_or("找不到待删除的批注。")?;
        let removed: HashSet<_> = self
            .annotations
            .iter()
            .filter_map(|i| items[*i].as_str())
            .collect();
        page["/Annots"] = Value::Array(
            items
                .iter()
                .enumerate()
                .filter(|(i, item)| {
                    if self.annotations.contains(i) {
                        return false;
                    }
                    let annot = pdf.resolve(item);
                    !(annot["/Subtype"] == "/Popup"
                        && annot["/Parent"]
                            .as_str()
                            .is_some_and(|id| removed.contains(id)))
                })
                .map(|(_, item)| item.clone())
                .collect(),
        );
        Ok(())
    }
}

impl Scan {
    fn patch(&self, pdf: &Pdf, selected: &[usize]) -> Result<Value, String> {
        let header = &pdf.info["qpdf"][0];
        let mut patch = Patch {
            objects: Map::new(),
            next: header["maxobjectid"]
                .as_u64()
                .ok_or("缺少 PDF 对象编号。")?
                + 1,
        };
        let mut pending = BTreeMap::<usize, Edits>::new();
        for &index in selected {
            for hit in &self.groups.get(index).ok_or("请重新选择水印。")?.hits {
                let edits = pending.entry(hit.frame).or_default();
                match &hit.location {
                    Location::Paint(range) => {
                        edits.replacements.push((range.clone(), String::new()))
                    }
                    Location::Path(range) => edits.replacements.push((range.clone(), "n".into())),
                    Location::Annotation(index) => {
                        edits.annotations.insert(*index);
                    }
                }
            }
        }
        // Children were recorded after their callers. Work upwards, cloning only
        // edited invocations; never mutate shared streams or inherited resources.
        while let Some((index, mut edits)) = pending.pop_last() {
            let frame = &self.frames[index];
            let mut dict = pdf.object(&frame.object).clone();
            if !edits.annotations.is_empty() {
                edits.remove_annotations(pdf, &mut dict)?;
            }
            if !edits.forms.is_empty() {
                let mut res = pdf.resources(&self.frames, index)?.clone();
                let mut objects = pdf.resolve(&res["/XObject"]).clone();
                for (name, id) in edits.forms.drain(..) {
                    objects[name] = Value::String(id);
                }
                res["/XObject"] = objects;
                dict["/Resources"] = res;
            }
            if let Some((parent, call)) = &frame.caller {
                let data = edits.apply(&pdf.content(frame)?)?;
                let parent_res = pdf.resources(&self.frames, *parent)?;
                let names = pdf.resolve(&parent_res["/XObject"]);
                let mut name = format!("/WM{}", patch.next);
                while names.get(&name).is_some() {
                    name.push('_')
                }
                let id = patch.stream(dict, &data);
                let caller = pending.entry(*parent).or_default();
                caller
                    .replacements
                    .push((call.clone(), format!("{name} Do")));
                caller.forms.push((name, id));
            } else {
                if !edits.replacements.is_empty() {
                    let data = edits.apply(&pdf.content(frame)?)?;
                    dict["/Contents"] = Value::String(patch.stream(json!({}), &data));
                }
                let mut entry = json!({});
                entry["value"] = dict;
                patch.objects.insert(format!("obj:{}", frame.object), entry);
            }
        }
        let mut value = json!({"qpdf": [header, null]});
        value["qpdf"][1] = Value::Object(patch.objects);
        Ok(value)
    }

    fn prepare(&self, selected: &[usize]) -> Result<NamedTempFile, String> {
        let dir = self.dir.path();
        let pdf = Pdf::reopen(dir)?;
        let mut file = BufWriter::new(fs::File::create(dir.join("update.json")).map_err(io_error)?);
        serde_json::to_writer(&mut file, &self.patch(&pdf, selected)?)
            .map_err(|e| format!("无法暂存修改：{e}"))?;
        file.flush().map_err(io_error)?;
        drop(file);
        let output = NamedTempFile::new_in(dir).map_err(io_error)?;
        let result = qpdf_command()?
            .current_dir(dir)
            .args([
                "source.pdf",
                "--update-from-json=update.json",
                "--remove-unreferenced-resources=yes",
                "-",
            ])
            .stdout(Stdio::from(output.as_file().try_clone().map_err(io_error)?))
            .output()
            .map_err(io_error)?;
        if !result.status.success() {
            return Err(format!(
                "无法安全删除水印：{}",
                String::from_utf8_lossy(&result.stderr).trim()
            ));
        }
        if page_count(output.path())? != self.pages {
            return Err("输出页数与原件不符，未保存。".into());
        }
        Ok(output)
    }

    // The file rendered by PDFium is also the one copied to the destination.
    // Only the latest selection is cached, not a bitmap for each page.
    fn with_output<T>(
        &self,
        selected: &[usize],
        use_file: impl FnOnce(&Path) -> Result<T, String>,
    ) -> Result<T, String> {
        if selected.is_empty() {
            return Err("请先勾选要删除的水印。".into());
        }
        let mut proof = self.proof.lock().map_err(|_| "请重新扫描 PDF。")?;
        if let Some((indices, file)) = &*proof
            && indices == selected
        {
            return use_file(file.path());
        }
        let output = self.prepare(selected)?;
        let result = use_file(output.path());
        *proof = Some((selected.to_vec(), output));
        result
    }

    pub(crate) fn preview(
        &self,
        selected: &[usize],
        page: usize,
    ) -> Result<image::RgbImage, String> {
        if !(1..=self.pages).contains(&page) {
            return Err("预览页码超出范围。".into());
        }
        let render = |path: &Path| {
            let doc = Document::open(path)?;
            let (w, h) = doc.size(page - 1)?;
            let scale = 1300. / w.max(h);
            doc.render(
                page - 1,
                (w * scale).round().max(1.) as u32,
                (h * scale).round().max(1.) as u32,
            )
        };
        if selected.is_empty() {
            render(&self.dir.path().join("source.pdf"))
        } else {
            self.with_output(selected, render)
        }
    }

    pub(crate) fn save(&self, selected: &[usize], output: &Path) -> Result<String, String> {
        ensure_new(output, &self.source)?;
        self.with_output(selected, |path| {
            let mut temp = NamedTempFile::new_in(output.parent().unwrap_or(Path::new(".")))
                .map_err(io_error)?;
            io::copy(&mut fs::File::open(path).map_err(io_error)?, &mut temp).map_err(io_error)?;
            temp.persist_noclobber(output)
                .map_err(|e| format!("未保存，请检查文件名和目录权限：{}", e.error))?;
            Ok(format!(
                "已删除 {} 组水印，另存为 {}",
                selected.len(),
                output.display()
            ))
        })
    }
}

fn io_error(e: io::Error) -> String {
    format!("无法生成去水印文件：{e}")
}
