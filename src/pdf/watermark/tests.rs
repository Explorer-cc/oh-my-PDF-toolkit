use std::fs;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::json;

use super::*;

fn stream(dict: Value, data: &[u8]) -> Value {
    json!({"stream":{"dict":dict,"data":STANDARD.encode(data)}})
}

fn sample(dir: &Path, first: &[u8], second: &[u8]) -> PathBuf {
    let form = json!({"/Type":"/XObject","/Subtype":"/Form","/BBox":[0,0,200,200]});
    let doc = json!({"qpdf":[{"jsonversion":2,"pdfversion":"1.7"},{
        "trailer":{"value":{"/Root":"1 0 R","/Size":18}},
        "obj:1 0 R":{"value":{"/Type":"/Catalog","/Pages":"2 0 R",
            "/OCProperties":{"/OCGs":["12 0 R"],"/D":{"/Order":["12 0 R"]}}}},
        "obj:2 0 R":{"value":{"/Type":"/Pages","/Kids":["3 0 R","4 0 R"],"/Count":2,"/MediaBox":[0,0,200,200],
            "/Resources":{"/Font":{"/H":"7 0 R"},"/Properties":{"/Layer":"12 0 R"},
                "/ExtGState":{"/Light":{"/ca":0.35}},
                "/XObject":{"/I":"8 0 R","/A":"9 0 R","/B":"10 0 R","/C":"11 0 R"}}}},
        "obj:3 0 R":{"value":{"/Type":"/Page","/Parent":"2 0 R","/Contents":"5 0 R","/Annots":"13 0 R"}},
        "obj:4 0 R":{"value":{"/Type":"/Page","/Parent":"2 0 R","/Contents":"6 0 R"}},
        "obj:5 0 R":stream(json!({}), first), "obj:6 0 R":stream(json!({}), second),
        "obj:7 0 R":{"value":{"/Type":"/Font","/Subtype":"/Type1","/BaseFont":"/Helvetica"}},
        "obj:8 0 R":stream(json!({"/Type":"/XObject","/Subtype":"/Image","/Width":1,"/Height":1,"/ColorSpace":"/DeviceRGB","/BitsPerComponent":8}), &[255,0,0]),
        "obj:9 0 R":stream(form.clone(), b"/B Do"), "obj:10 0 R":stream(form.clone(), b"/C Do"),
        "obj:11 0 R":stream(form, b"BT /H 10 Tf 8 90 Td (FORM) Tj ET"),
        "obj:12 0 R":{"value":{"/Type":"/OCG","/Name":"u:Watermark"}},
        "obj:13 0 R":{"value":["14 0 R","15 0 R","16 0 R","17 0 R"]},
        "obj:14 0 R":{"value":{"/Type":"/Annot","/Subtype":"/Stamp","/Rect":[110,80,150,100],"/Contents":"u:Draft"}},
        "obj:15 0 R":{"value":{"/Type":"/Annot","/Subtype":"/FreeText","/Rect":[110,50,120,70],"/DA":"u:/H 10 Tf 0 g","/Contents":"u:Note"}},
        "obj:16 0 R":{"value":{"/Type":"/Annot","/Subtype":"/Link","/Rect":[110,30,130,40]}},
        "obj:17 0 R":{"value":{"/Type":"/Annot","/Subtype":"/Watermark","/Rect":[30,30,55,55]}}
    }]});
    let input = dir.join("原件.pdf");
    let json = dir.join("doc.json");
    fs::write(&json, serde_json::to_vec(&doc).unwrap()).unwrap();
    let output = qpdf_command()
        .unwrap()
        .arg("--json-input")
        .arg(json)
        .arg(&input)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    input
}

fn group<'a>(scan: &'a Scan, label: &str) -> (usize, &'a Group) {
    scan.groups
        .iter()
        .enumerate()
        .find(|(_, g)| g.title.contains(label))
        .unwrap_or_else(|| {
            panic!(
                "missing {label}: {:?}",
                scan.groups
                    .iter()
                    .map(|g| (&g.title, &g.reasons))
                    .collect::<Vec<_>>()
            )
        })
}

#[test]
fn selected_marks_disappear_without_changing_normal_text_images_or_links() {
    let dir = tempfile::tempdir().unwrap();
    let source = sample(
        dir.path(),
        br#"
        BT /H 10 Tf 10 175 Td (COPY) Tj ET
        q /Light gs .6 g BT /H 32 Tf .866 .5 -.5 .866 20 60 Tm (COPY) Tj ET Q
        q /Light gs 200 0 0 200 0 0 cm /I Do Q
        q /Light gs 15 0 0 15 150 150 cm /I Do 1 0 0 1 2 0 cm /I Do Q
        /OC /Layer BDC 10 110 20 10 re f EMC
        /Artifact <</Subtype /Watermark>> BDC BT /H 12 Tf 20 25 Td (TAG) Tj ET EMC
        q BT /H 10 Tf 3 Tr (OCR) Tj ET Q
    "#,
        br#"BT /H 10 Tf 10 175 Td (COPY) Tj ET q 10 0 0 10 185 5 cm /I Do Q"#,
    );
    let original = fs::read(&source).unwrap();
    let result = scan(&source, 4, 1).unwrap();
    let (text, word) = group(&result, "COPY");
    assert!(word.recommended);
    for signal in ["大字号", "旋转", "非黑色", "半透明"] {
        assert!(word.reasons.contains(signal));
    }
    let header = result
        .groups
        .iter()
        .find(|g| g.title == word.title && !g.recommended)
        .unwrap();
    assert_eq!(header.pages, [1, 2]);
    assert!(header.reasons.contains("跨页重复"));
    let (_, hidden) = group(&result, "OCR");
    assert!(hidden.reasons.contains("不可见") && !hidden.recommended);
    let (tag, artifact) = group(&result, "TAG");
    assert!(artifact.reasons.contains("Artifact") && artifact.recommended);
    let (full, _) = group(&result, "整页图片");
    let tiled = result
        .groups
        .iter()
        .position(|g| g.title.starts_with("图片") && g.occurrences == 2)
        .unwrap();
    let (layer, drawing) = group(&result, "图层绘图");
    assert!(drawing.recommended);
    let (stamp, seal) = group(&result, "图章批注");
    assert!(!seal.recommended);
    let selected = [
        text,
        full,
        tiled,
        tag,
        layer,
        stamp,
        group(&result, "水印批注").0,
    ];
    let before = result.preview(&[], 1).unwrap();
    let after = result.preview(&selected, 1).unwrap();
    assert_ne!(before.get_pixel(5, 5), after.get_pixel(5, 5));
    assert_eq!(after.get_pixel(5, 5).0, [255; 3]);
    assert_eq!(
        result.preview(&selected, 2).unwrap(),
        result.preview(&[], 2).unwrap()
    );
    let output = dir.path().join("保留正文.pdf");
    result.save(&selected, &output).unwrap();
    let cleaned = scan(&output, 4, 1).unwrap();
    assert_eq!(cleaned.preview(&[], 1).unwrap(), after);
    let (_, keep) = group(&cleaned, "COPY");
    assert_eq!((keep.occurrences, keep.pages.as_slice()), (2, &[1, 2][..]));
    assert!(cleaned.groups.iter().any(|g| g.title.contains("Note")));
    assert!(
        !cleaned
            .groups
            .iter()
            .any(|g| g.title.contains("TAG") || g.title.contains("图章批注") || g.recommended)
    );
    let pdf = Pdf::reopen(cleaned.dir.path()).unwrap();
    let annots = pdf
        .resolve(&pdf.object(&cleaned.frames[0].object)["/Annots"])
        .as_array()
        .unwrap();
    assert_eq!(annots.len(), 2);
    assert!(annots.iter().any(|a| pdf.resolve(a)["/Subtype"] == "/Link"));
    assert!(result.save(&selected, &source).is_err());
    assert!(result.save(&selected, &output).is_err());
    assert!(result.save(&[], &dir.path().join("empty.pdf")).is_err());
    assert_eq!(fs::read(source).unwrap(), original);
}

#[test]
fn nested_watermark_and_ordinary_call_share_a_form() {
    let dir = tempfile::tempdir().unwrap();
    let source = sample(
        dir.path(),
        b"q /Light gs /A Do Q q 1 0 0 1 0 50 cm /A Do Q",
        b"/A Do",
    );
    let shallow = scan(&source, 2, 2).unwrap();
    assert!(!shallow.notice.is_empty());
    assert!(!shallow.groups.iter().any(|g| g.title.contains("FORM")));
    let deep = scan(&source, 4, 2).unwrap();
    let (form, mark) = group(&deep, "FORM");
    assert!(mark.reasons.contains("嵌套对象"));
    let clean = deep.preview(&[form], 1).unwrap();
    let original = deep.preview(&[], 1).unwrap();
    // The alpha of the nested mark can be compounded by the renderer. Check
    // the whole region for pure white instead of assuming a shade of gray.
    let region =
        |img: &image::RgbImage, y| image::imageops::crop_imm(img, 0, y, 400, 140).to_image();
    let white = |img: &image::RgbImage| img.pixels().all(|pixel| pixel.0 == [255; 3]);
    assert!(!white(&region(&original, 620)));
    assert!(white(&region(&clean, 620)));
    assert!(!white(&region(&original, 300)));
    assert_eq!(region(&original, 300), region(&clean, 300));
    assert_eq!(
        deep.preview(&[form], 2).unwrap(),
        deep.preview(&[], 2).unwrap()
    );
    assert!(
        scan(&source, 6, 5)
            .unwrap()
            .groups
            .iter()
            .all(|g| g.score >= 5)
    );
}

#[test]
fn encrypted_inputs_are_not_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    let source = sample(dir.path(), b"", b"");
    for password in ["", "secret"] {
        let path = dir.path().join(format!("locked{password}.pdf"));
        let result = qpdf_command()
            .unwrap()
            .arg(&source)
            .args(["--encrypt", password, "owner", "256", "--"])
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(scan(&path, 4, 2).err().unwrap().contains("加密"));
    }
}
