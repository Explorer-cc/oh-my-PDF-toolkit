use std::fs;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::json;
use tempfile::tempdir;

use super::{Operation, convert, qpdf_command};
use crate::pdf::render::Document;

fn build_fixture(input: &std::path::Path, data: &serde_json::Value) {
    let json_path = input.with_extension("json");
    fs::write(&json_path, serde_json::to_vec(data).unwrap()).unwrap();
    let build = qpdf_command().unwrap().arg("--json-input").arg(json_path).arg(input).output().unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
}

#[test]
fn paints_screen_annotations_fields_and_only_visible_layers_without_rasterizing_text() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("表单.pdf");
    let appearance = |color: &str| json!({"stream": {
        "dict": {"/Type": "/XObject", "/Subtype": "/Form", "/BBox": [0,0,30,30], "/Resources": {}},
        "data": STANDARD.encode(format!("{color} rg 0 0 30 30 re f\n"))
    }});
    let contents = "BT /F1 16 Tf 10 70 Td (Body) Tj ET\n\
        /OC /Shown BDC 0 0 1 rg 110 10 30 30 re f EMC\n\
        /OC /Hidden BDC 0 g 160 10 30 30 re f EMC\n";
    let data = json!({"qpdf": [{"jsonversion": 2, "pdfversion": "1.7"}, {
        "trailer": {"value": {"/Root": "1 0 R"}},
        "obj:1 0 R": {"value": {"/Type": "/Catalog", "/Pages": "2 0 R",
            "/AcroForm": {"/Fields": ["5 0 R"]},
            "/OCProperties": {"/OCGs": ["9 0 R", "10 0 R"],
                "/D": {"/ON": ["9 0 R"], "/OFF": ["10 0 R"], "/Order": ["9 0 R","10 0 R"]}}}},
        "obj:2 0 R": {"value": {"/Type": "/Pages", "/Count": 1, "/Kids": ["3 0 R"]}},
        "obj:3 0 R": {"value": {"/Type": "/Page", "/Parent": "2 0 R", "/MediaBox": [0,0,200,100],
            "/Resources": {"/Properties": {"/Shown": "9 0 R", "/Hidden": "10 0 R"},
                "/Font": {"/F1": {"/Type": "/Font", "/Subtype": "/Type1", "/BaseFont": "/Helvetica"}}},
            "/Contents": "4 0 R", "/Annots": ["5 0 R","6 0 R"]}},
        "obj:4 0 R": {"stream": {"dict": {}, "data": STANDARD.encode(contents)}},
        "obj:5 0 R": {"value": {"/Type": "/Annot", "/Subtype": "/Widget", "/FT": "/Btn",
            "/T": "u:Check", "/Rect": [10,10,40,40], "/F": 4, "/V": "/Yes", "/AS": "/Yes",
            "/AP": {"/N": {"/Yes": "7 0 R", "/Off": "8 0 R"}}}},
        "obj:6 0 R": {"value": {"/Type": "/Annot", "/Subtype": "/Stamp", "/F": 0,
            "/Rect": [60,10,90,40], "/AP": {"/N": "8 0 R"}}},
        "obj:7 0 R": appearance("1 0 0"),
        "obj:8 0 R": appearance("0 1 0"),
        "obj:9 0 R": {"value": {"/Type": "/OCG", "/Name": "u:Shown"}},
        "obj:10 0 R": {"value": {"/Type": "/OCG", "/Name": "u:Hidden"}}
    }]});
    build_fixture(&input, &data);

    let (out, _) = convert(Operation::Flatten, &input, dir.path()).unwrap();
    assert_eq!(out, dir.path().join("表单_扁平化.pdf"));
    let page = Document::open(&out).unwrap().render(0, 200, 100).unwrap();
    assert_eq!(page.get_pixel(25, 75).0, [255, 0, 0], "selected checkbox");
    assert_eq!(page.get_pixel(75, 75).0, [0, 255, 0], "screen-only stamp");
    assert_eq!(page.get_pixel(125, 75).0, [0, 0, 255], "visible layer");
    assert_eq!(page.get_pixel(175, 75).0, [255; 3], "hidden layer");
    let qdf = qpdf_command().unwrap().args(["--qdf", "--object-streams=disable"])
        .arg(&out).arg("-").output().unwrap();
    assert!(qdf.status.success(), "{}", String::from_utf8_lossy(&qdf.stderr));
    let pdf = String::from_utf8_lossy(&qdf.stdout);
    for object in ["/AcroForm", "/Annots", "/OCProperties", "/Subtype /Image"] {
        assert!(!pdf.contains(object), "unexpected {object}");
    }
    assert!(pdf.contains("/Type /Font") && pdf.contains("(Body)"));
}

#[test]
fn stale_form_uses_the_new_value_or_refuses_lossy_regeneration() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("修改过的表单.pdf");
    let mut data = json!({"qpdf": [{"jsonversion": 2, "pdfversion": "1.7"}, {
        "trailer": {"value": {"/Root": "1 0 R"}},
        "obj:1 0 R": {"value": {"/Type": "/Catalog", "/Pages": "2 0 R",
            "/AcroForm": {"/Fields": ["4 0 R"], "/NeedAppearances": true,
                "/DR": {"/Font": {"/Helv": "6 0 R"}}}}},
        "obj:2 0 R": {"value": {"/Type": "/Pages", "/Count": 1, "/Kids": ["3 0 R"]}},
        "obj:3 0 R": {"value": {"/Type": "/Page", "/Parent": "2 0 R", "/MediaBox": [0,0,200,100],
            "/Resources": {}, "/Annots": ["4 0 R"]}},
        "obj:4 0 R": {"value": {"/Type": "/Annot", "/Subtype": "/Widget", "/FT": "/Tx",
            "/T": "u:Name", "/Rect": [10,10,190,40], "/DA": "u:/Helv 14 Tf 0 g",
            "/V": "u:Updated", "/AP": {"/N": "5 0 R"}}},
        "obj:5 0 R": {"stream": {"dict": {"/Type": "/XObject", "/Subtype": "/Form",
            "/BBox": [0,0,180,30], "/Resources": {"/Font": {"/Helv": "6 0 R"}}},
            "data": STANDARD.encode("/Tx BMC q BT /Helv 14 Tf 5 10 Td (Old) Tj ET Q EMC\n")}},
        "obj:6 0 R": {"value": {"/Type": "/Font", "/Subtype": "/Type1", "/BaseFont": "/Helvetica"}}
    }]});
    build_fixture(&input, &data);
    let original = fs::read(&input).unwrap();
    let (out, warning) = convert(Operation::Flatten, &input, dir.path()).unwrap();
    assert!(warning.unwrap().contains("表单"));
    assert_eq!(fs::read(&input).unwrap(), original);
    let qdf = qpdf_command().unwrap().args(["--qdf", "--object-streams=disable"])
        .arg(out).arg("-").output().unwrap();
    let pdf = String::from_utf8_lossy(&qdf.stdout);
    assert!(pdf.contains("(Updated)") && !pdf.contains("(Old)"), "{pdf}");

    data["qpdf"][1]["obj:4 0 R"]["value"]["/V"] = json!("u:张三");
    build_fixture(&input, &data);
    assert!(convert(Operation::Flatten, &input, dir.path()).unwrap_err().contains("另存"));
    assert!(!dir.path().join("修改过的表单_扁平化 (2).pdf").exists());
}
