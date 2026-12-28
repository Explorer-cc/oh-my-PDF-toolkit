use super::{Pdf, Result, run};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    fmt::Write as _,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

pub(crate) struct Tile {
    pub index: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
pub(crate) struct Sheet {
    pub width: f64,
    pub height: f64,
    pub tiles: Vec<Tile>,
}

fn inherited<'a>(pdf: &'a Pdf, mut page: &'a Value, key: &str) -> Result<&'a Value> {
    for _ in 0..128 {
        let value = pdf.resolve(&page[key]);
        if !value.is_null() || page["/Parent"].is_null() {
            return Ok(value);
        }
        page = pdf.resolve(&page["/Parent"]);
    }
    Err("页面继承关系异常。".into())
}
fn bounds(pdf: &Pdf, v: &Value) -> Result<[f64; 4]> {
    let mut r = [0.; 4];
    for (i, f) in r.iter_mut().enumerate() {
        *f = pdf.resolve(&v[i]).as_f64().ok_or("页面边界数据无效。")?;
    }
    if r[0] > r[2] {
        r.swap(0, 2);
    }
    if r[1] > r[3] {
        r.swap(1, 3);
    }
    Ok(r)
}

/// Pull out only selected painting streams. Large fonts and images stay in
/// qpdf and are referenced from the original resource dictionaries.
fn extract(doc: &Pdf, needed: &BTreeSet<usize>) -> Result<HashMap<String, PathBuf>> {
    let mut refs = BTreeSet::new();
    for i in needed {
        let streams = doc.data["pages"][*i]["contents"]
            .as_array()
            .ok_or("缺少页面绘制指令。")?;
        for id in streams {
            refs.insert(id.as_str().ok_or("绘制指令无效。")?);
        }
    }
    if refs.is_empty() {
        return Ok(HashMap::new());
    }
    let mut args = String::new();
    for id in refs {
        let (n, g) = id
            .strip_suffix(" R")
            .and_then(|s| s.split_once(' '))
            .ok_or("绘制对象编号错误。")?;
        writeln!(
            args,
            "--json-object={},{}",
            n.parse::<u32>().map_err(|_| "对象编号错误。")?,
            g.parse::<u16>().map_err(|_| "代号错误。")?
        )
        .unwrap();
    }
    fs::write(doc.dir.path().join("refs"), args).map_err(|e| e.to_string())?;
    let result = run(super::qpdf_command()?.current_dir(doc.dir.path()).args([
        "source.pdf",
        "--json=2",
        "--json-key=qpdf",
        "--json-stream-data=file",
        "--json-stream-prefix=paint",
        "--decode-level=specialized",
        "@refs",
    ]))?;
    let streams: Value = serde_json::from_slice(&result).map_err(|e| e.to_string())?;
    let mut files = HashMap::new();
    for (id, entry) in streams["qpdf"][1].as_object().ok_or("缺少绘制对象。")? {
        let stream = &entry["stream"];
        if !stream["dict"]["/Filter"].is_null() {
            return Err("存在无法解码的绘制指令。".into());
        }
        if let Some(name) = stream["datafile"].as_str() {
            let id = id.strip_prefix("obj:").ok_or("绘制指令编号错误。")?;
            files.insert(id.to_owned(), doc.dir.path().join(name));
        }
    }
    Ok(files)
}
struct Form {
    id: String,
    bbox: [f64; 4],
    rotation: i64,
}
impl Form {
    // Map the original crop rectangle into the destination tile. PDF rotation
    // is clockwise while PDF coordinates start at the bottom left.
    fn transform(&self, t: &Tile) -> [f64; 6] {
        let [l, b, r, top] = self.bbox;
        let (w, h) = (r - l, top - b);
        let (x, y) = (t.x, t.y);
        let (a, d) = (t.width / w, t.height / h);
        let (u, v) = (t.width / h, t.height / w);
        match self.rotation {
            90 => [0., -v, u, 0., x - u * b, y + v * r],
            180 => [-a, 0., 0., -d, x + a * r, y + d * top],
            270 => [0., v, -u, 0., x + u * top, y - v * l],
            _ => [a, 0., 0., d, x - a * l, y - d * b],
        }
    }
}
fn build(doc: &mut Pdf, index: usize, files: &HashMap<String, PathBuf>) -> Result<Form> {
    let page = &doc.data["pages"][index];
    let dict = doc.resolve(&page["object"]);
    let mut bbox = bounds(doc, inherited(doc, dict, "/MediaBox")?)?;
    let crop = inherited(doc, dict, "/CropBox")?;
    if !crop.is_null() {
        let rect = bounds(doc, crop)?;
        for i in 0..2 {
            bbox[i] = bbox[i].max(rect[i]);
            bbox[i + 2] = bbox[i + 2].min(rect[i + 2]);
        }
    }
    if bbox[0] >= bbox[2] || bbox[1] >= bbox[3] {
        return Err("可见区域无效。".into());
    }
    let rotation = inherited(doc, dict, "/Rotate")?
        .as_i64()
        .unwrap_or(0)
        .rem_euclid(360);
    if rotation % 90 != 0 {
        return Err("无效的页面旋转角度。".into());
    }
    let mut form = json!({"/Type":"/XObject","/Subtype":"/Form","/BBox":bbox});
    let res = inherited(doc, dict, "/Resources")?;
    if !res.is_null() {
        form["/Resources"] = res.clone();
    }
    if !dict["/Group"].is_null() {
        form["/Group"] = dict["/Group"].clone();
    }
    let name = format!("form-{index}");
    let mut output = fs::File::create(doc.dir.path().join(&name)).map_err(|e| e.to_string())?;
    for id in page["contents"].as_array().ok_or("页面内容缺失。")? {
        let path = files
            .get(id.as_str().unwrap_or(""))
            .ok_or("缺少绘制指令。")?;
        let mut src = fs::File::open(path).map_err(|e| e.to_string())?;
        std::io::copy(&mut src, &mut output).map_err(|e| e.to_string())?;
        output.write_all(b"\n").map_err(|e| e.to_string())?;
    }
    drop(output);
    let id = doc.new_stream(json!({"dict":form,"datafile":name}));
    Ok(Form { id, bbox, rotation })
}

pub(crate) fn save(
    source: &Path,
    stamp: crate::pdf::SourceStamp,
    destination: &Path,
    sheets: &[Sheet],
) -> Result<()> {
    let mut doc = Pdf::edit(source)?;
    stamp.check(source)?;
    // Form XObjects cannot reference live page annotations. Paint visible
    // appearances before extracting the original page content streams.
    let annotations = doc.data["pages"].as_array().is_some_and(|pages| {
        pages.iter().any(|p| {
            let value = &doc.resolve(&p["object"])["/Annots"];
            doc.resolve(value).as_array().is_some_and(|v| !v.is_empty())
        })
    });
    if annotations {
        run(super::qpdf_command()?.current_dir(doc.dir.path()).args([
            "source.pdf",
            "--generate-appearances",
            "--flatten-annotations=screen",
            "static.pdf",
        ]))?;
        doc = Pdf::edit(&doc.dir.path().join("static.pdf"))?;
    }
    let needed: BTreeSet<_> = sheets
        .iter()
        .flat_map(|s| s.tiles.iter().map(|t| t.index))
        .collect();
    let files = extract(&doc, &needed)?;
    let mut forms = HashMap::new();
    for i in needed {
        forms.insert(i, build(&mut doc, i, &files)?);
    }
    let (catalog, old) = doc.catalog()?;
    let parent = doc.alloc();
    let mut kids = Vec::new();
    for sheet in sheets {
        let mut resources = json!({});
        let mut commands = String::new();
        for (i, tile) in sheet.tiles.iter().enumerate() {
            let form = &forms[&tile.index];
            let key = format!("/Part{i}");
            resources[&key] = json!(form.id);
            let [a, b, c, d, e, f] = form.transform(tile);
            writeln!(
                commands,
                "q {a:.10} {b:.10} {c:.10} {d:.10} {e:.10} {f:.10} cm {key} Do Q"
            )
            .unwrap();
        }
        let stream = doc.new_stream(json!({"dict":{},"data":STANDARD.encode(commands)}));
        let id = doc.alloc();
        doc.set(
            &id,
            json!({"/Type":"/Page","/Parent":parent,"/MediaBox":[0,0,sheet.width,sheet.height],
            "/Resources":{"/XObject":resources},"/Contents":stream}),
        );
        kids.push(id);
    }
    doc.set(
        &parent,
        json!({"/Type":"/Pages","/Count":kids.len(),"/Kids":kids}),
    );
    let mut catalog_data = json!({"/Type":"/Catalog","/Pages":parent});
    for key in ["/OCProperties", "/OutputIntents", "/Lang"] {
        if !old[key].is_null() {
            catalog_data[key] = old[key].clone();
        }
    }
    doc.set(&catalog, catalog_data);
    let result = doc.modified()?;
    stamp.check(source)?;
    super::publish(&result, destination)
}
