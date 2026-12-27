use std::{collections::BTreeSet, fs, io::Read, path::Path, process::Command};

use serde_json::Value;

use super::{Frame, qpdf_command};

pub(super) struct Pdf<'a> {
    pub dir: &'a Path,
    pub info: Value,
}

fn run(command: &mut Command) -> Result<Vec<u8>, String> {
    let result = command
        .output()
        .map_err(|e| format!("无法运行 qpdf：{e}"))?;
    if !result.status.success() {
        let reason = String::from_utf8_lossy(&result.stderr);
        if reason.contains("invalid password") {
            return Err("文件已加密，请先使用“PDF 密码”移除密码。".into());
        }
        return Err(format!("无法安全解析 PDF：{}", reason.trim()));
    }
    Ok(result.stdout)
}

fn metadata(dir: &Path, data: &[u8]) -> Result<Value, String> {
    let info: Value = serde_json::from_slice(data).map_err(|e| format!("无法读取页面结构：{e}"))?;
    if info["encrypt"]["encrypted"] != false {
        return Err("文件已加密，请先使用“PDF 密码”移除密码。".into());
    }
    fs::write(dir.join("index.json"), data).map_err(|e| format!("无法暂存页面结构：{e}"))?;
    Ok(info)
}

impl<'a> Pdf<'a> {
    pub fn extract(dir: &'a Path) -> Result<Self, String> {
        let mut command = qpdf_command()?;
        let info = metadata(
            dir,
            &run(command.current_dir(dir).args([
                "source.pdf",
                "--json=2",
                "--json-key=qpdf",
                "--json-key=pages",
                "--json-key=encrypt",
                "--suppress-password-recovery",
                "--decode-level=none",
            ]))?,
        )?;
        let pdf = Self { dir, info };
        // Only ask for painting instructions. Decoding every image and font can dwarf the PDF.
        let mut ids = BTreeSet::new();
        for page in pdf.pages()? {
            for id in page["contents"].as_array().into_iter().flatten() {
                ids.insert(id.as_str().ok_or("页面内容流引用无效。")?);
            }
        }
        for (key, obj) in pdf.info["qpdf"][1].as_object().ok_or("缺少 PDF 对象。")? {
            let dict = &obj["stream"]["dict"];
            if is_form(dict)
                && let Some(id) = key.strip_prefix("obj:")
            {
                ids.insert(id);
            }
        }
        if !ids.is_empty() {
            // A response file avoids the Windows command line length limit on long documents.
            let mut options = String::new();
            for id in ids {
                let (number, generation) = id
                    .strip_suffix(" R")
                    .and_then(|r| r.split_once(' '))
                    .filter(|(n, g)| n.parse::<u32>().is_ok() && g.parse::<u16>().is_ok())
                    .ok_or("PDF 对象编号无效。")?;
                options.push_str("--json-object=");
                options.push_str(number);
                options.push(',');
                options.push_str(generation);
                options.push('\n');
            }
            fs::write(dir.join("objects"), options)
                .map_err(|e| format!("无法暂存对象列表：{e}"))?;
            let bytes = run(qpdf_command()?.current_dir(dir).args([
                "source.pdf",
                "--json=2",
                "--json-key=qpdf",
                "--json-stream-data=file",
                "--json-stream-prefix=paint",
                "--decode-level=specialized",
                "@objects",
            ]))?;
            let extracted: Value =
                serde_json::from_slice(&bytes).map_err(|e| format!("无法读取内容流：{e}"))?;
            let streams = extracted["qpdf"][1]
                .as_object()
                .ok_or("无法获取绘图指令。")?;
            if streams
                .values()
                .any(|s| !s["stream"]["dict"]["/Filter"].is_null())
            {
                return Err("文件包含无法解码的绘图指令，已停止扫描。".into());
            }
        }
        Ok(pdf)
    }

    pub fn reopen(dir: &'a Path) -> Result<Self, String> {
        let bytes =
            fs::read(dir.join("index.json")).map_err(|e| format!("无法打开扫描结果：{e}"))?;
        let info = serde_json::from_slice(&bytes).map_err(|e| format!("无法读取扫描结果：{e}"))?;
        Ok(Self { dir, info })
    }

    pub fn pages(&self) -> Result<&[Value], String> {
        self.info["pages"]
            .as_array()
            .filter(|a| !a.is_empty())
            .map(Vec::as_slice)
            .ok_or_else(|| "PDF 中没有可处理的页面。".into())
    }

    pub fn object(&self, id: &str) -> &Value {
        let object = &self.info["qpdf"][1][format!("obj:{id}")];
        if object["stream"].is_object() {
            &object["stream"]["dict"]
        } else {
            &object["value"]
        }
    }

    pub fn resolve<'b>(&'b self, value: &'b Value) -> &'b Value {
        match value.as_str() {
            Some(id) if id.ends_with(" R") && id.as_bytes()[0].is_ascii_digit() => self.object(id),
            _ => value,
        }
    }

    pub fn inherited<'b>(&'b self, mut page: &'b Value, key: &str) -> Result<&'b Value, String> {
        for _ in 0..=self.info["qpdf"][1].as_object().map_or(0, |o| o.len()) {
            if !page[key].is_null() || page["/Parent"].is_null() {
                return Ok(self.resolve(&page[key]));
            }
            page = self.resolve(&page["/Parent"]);
        }
        Err("页面树存在循环引用。".into())
    }

    pub fn resources(&self, frames: &[Frame], mut index: usize) -> Result<&Value, String> {
        loop {
            let frame = &frames[index];
            let dict = self.object(&frame.object);
            let Some((parent, _)) = &frame.caller else {
                return self.inherited(dict, "/Resources");
            };
            if !dict["/Resources"].is_null() {
                return Ok(self.resolve(&dict["/Resources"]));
            }
            index = *parent;
        }
    }

    pub fn content(&self, frame: &Frame) -> Result<Vec<u8>, String> {
        let mut data = Vec::new();
        let mut append = |id: &str| -> Result<(), String> {
            let n: u32 = id
                .split_once(' ')
                .and_then(|p| p.0.parse().ok())
                .ok_or("绘图对象编号无效。")?;
            fs::File::open(self.dir.join(format!("paint-{n}")))
                .and_then(|mut f| f.read_to_end(&mut data))
                .map_err(|e| format!("无法读取第 {} 页绘图指令：{e}", frame.page))?;
            Ok(())
        };
        if frame.caller.is_some() {
            append(&frame.object)?;
        } else {
            for id in self.info["pages"][frame.page - 1]["contents"]
                .as_array()
                .into_iter()
                .flatten()
            {
                append(id.as_str().ok_or("缺少页面内容流。")?)?;
            }
        }
        Ok(data)
    }
}

pub(super) fn is_form(dict: &Value) -> bool {
    dict["/Subtype"] == "/Form" || (dict["/Subtype"].is_null() && !dict["/BBox"].is_null())
}
