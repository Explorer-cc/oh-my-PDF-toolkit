use super::*;
use crate::pdf::render::Document;
use std::{fs, path::PathBuf};
use tempfile::tempdir;

fn mixed(dir: &Path) -> PathBuf {
    let input = dir.join("不同页宽.pdf");
    let data = json!({ "qpdf": [ {"jsonversion": 2, "pdfversion": "1.7"}, {
        "trailer": {"value": {"/Root": "1 0 R"}},
        "obj:1 0 R": {"value": {"/Type": "/Catalog", "/Pages": "2 0 R"}},
        "obj:2 0 R": {"value": {
            "/Type": "/Pages", "/Count": 4, "/Kids": ["3 0 R", "4 0 R", "5 0 R", "6 0 R"],
            "/MediaBox": "7 0 R", "/Resources": {"/Font": {"/F1": {
                "/Type": "/Font", "/Subtype": "/Type1", "/BaseFont": "/Helvetica"
            }}}
        }},
        "obj:3 0 R": {"value": {"/Type": "/Page", "/Parent": "2 0 R", "/CropBox": "8 0 R",
            "/TrimBox": [25,35,115,225], "/Contents": ["9 0 R", "10 0 R"], "/Annots": ["11 0 R"]}},
        "obj:4 0 R": {"value": {"/Type": "/Page", "/Parent": "2 0 R", "/CropBox": "8 0 R",
            "/Rotate": -90, "/Contents": ["9 0 R", "10 0 R"]}},
        "obj:5 0 R": {"value": {"/Type": "/Page", "/Parent": "2 0 R",
            "/MediaBox": [0,0,400,180], "/Contents": "10 0 R"}},
        "obj:6 0 R": {"value": {"/Type": "/Page", "/Parent": "2 0 R",
            "/MediaBox": [0,0,80,60], "/UserUnit": 2}},
        "obj:7 0 R": {"value": [0,0,240,300]},
        "obj:8 0 R": {"value": [20,30,120,230]},
        "obj:9 0 R": stream("1 0 0 rg 40 70 30 60 re f\n"),
        "obj:10 0 R": stream("0 g BT /F1 12 Tf 35 165 Td (Keep me) Tj ET\n"),
        "obj:11 0 R": {"value": {"/Type": "/Annot", "/Subtype": "/Link", "/Border": [0,0,0],
            "/Rect": [40,70,70,130], "/QuadPoints": [40,130,70,130,40,70,70,70]}}
    } ] });
    let json = dir.join("input.json");
    fs::write(&json, serde_json::to_vec(&data).unwrap()).unwrap();
    let result = qpdf_command()
        .unwrap()
        .arg("--json-input")
        .arg(&json)
        .arg(&input)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    input
}

#[test]
fn widest_preserves_aspect_order_vector_content_and_annotation_alignment() {
    let dir = tempdir().unwrap();
    let input = mixed(dir.path());
    let original = fs::read(&input).unwrap();
    let out = dir.path().join("结果.pdf");
    let widths = inspect(&input).unwrap();
    assert_eq!(widths.points, [100., 200., 400., 160.]);
    assert_eq!(
        widths.changes(widths.widest),
        "放大 3 页，缩小 0 页，1 页保持原尺寸。"
    );
    execute(&input, &out, Target::Widest).unwrap();
    assert_eq!(fs::read(&input).unwrap(), original);
    let document = Document::open(&out).unwrap();
    assert_eq!(document.len(), 4);
    for (page, height) in [800., 200., 180., 300.].into_iter().enumerate() {
        assert_eq!(document.size(page).unwrap(), (400., height));
    }
    let before = Document::open(&input).unwrap();
    for (page, w, h) in [(0, 100, 200), (1, 200, 100)] {
        let red_pixels = |doc: &Document| {
            let image = doc.render(page, w, h).unwrap();
            image
                .pixels()
                .enumerate()
                .filter_map(|(i, rgb)| (rgb.0 == [255, 0, 0]).then_some(i))
                .collect::<Vec<_>>()
        };
        let red = red_pixels(&document);
        assert_eq!(red.len(), 30 * 60);
        assert_eq!(red, red_pixels(&before));
    }
    let pdf = read_pdf(qpdf_command().unwrap().arg(&out)).unwrap();
    let objects = Objects(&pdf["qpdf"][1]);
    let first = objects.resolve(&pdf["pages"][0]["object"]);
    assert_eq!(
        objects.bounds(&first["/TrimBox"]).unwrap(),
        [100., 140., 460., 900.]
    );
    let annotation = objects.resolve(&first["/Annots"][0]);
    assert_eq!(
        objects.bounds(&annotation["/Rect"]).unwrap(),
        [160., 280., 280., 520.]
    );
    assert_eq!(annotation["/QuadPoints"][1].as_f64(), Some(520.));
    let streams = qpdf_command()
        .unwrap()
        .arg(&out)
        .args(["--stream-data=uncompress", "--object-streams=disable", "-"])
        .output()
        .unwrap();
    let text = b"(Keep me) Tj";
    assert!(
        streams
            .stdout
            .windows(text.len())
            .any(|bytes| bytes == text)
    );
}

#[test]
fn narrower_and_custom_targets_shrink_or_enlarge_as_needed() {
    let dir = tempdir().unwrap();
    let input = mixed(dir.path());
    for (name, mode, width) in [
        ("narrow", Target::Narrowest, 100.),
        ("custom", Target::Millimeters(63.5), 180.),
    ] {
        let out = dir.path().join(format!("{name}.pdf"));
        execute(&input, &out, mode).unwrap();
        let widths = inspect(&out).unwrap();
        for actual in widths.points {
            assert!((actual - width).abs() < 1e-6);
        }
    }
}

#[test]
fn reopening_a_fractional_width_does_not_rescale_the_result() {
    let dir = tempdir().unwrap();
    let input = mixed(dir.path());
    let first = dir.path().join("first.pdf");
    let second = dir.path().join("second.pdf");
    let mode = Target::Millimeters(180.5);
    execute(&input, &first, mode).unwrap();
    let widths = inspect(&first).unwrap();
    assert!(widths.uniform());
    assert_eq!(
        widths.changes(widths.target(mode).unwrap()),
        "所有页面都已等宽，无需缩放。"
    );
    execute(&first, &second, Target::Widest).unwrap();
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
}

#[test]
fn already_uniform_document_is_copied_and_existing_files_are_never_replaced() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("equal.pdf");
    let out = dir.path().join("copy.pdf");
    let bytes = include_bytes!("../tools/page_tools/testdata/labels.pdf");
    fs::write(&input, bytes).unwrap();
    execute(&input, &out, Target::Widest).unwrap();
    assert_eq!(fs::read(&out).unwrap(), bytes);
    fs::write(&out, b"existing result").unwrap();
    assert!(execute(&input, &out, Target::Widest).is_err());
    assert_eq!(fs::read(&out).unwrap(), b"existing result");
    assert!(execute(&input, &input, Target::Narrowest).is_err());
    assert_eq!(fs::read(&input).unwrap(), bytes);
}

#[test]
fn rejects_invalid_measurements_without_creating_output() {
    let dir = tempdir().unwrap();
    let input = mixed(dir.path());
    let out = dir.path().join("invalid.pdf");
    for value in [0., -1., f64::NAN, f64::INFINITY, 5080.1] {
        assert!(execute(&input, &out, Target::Millimeters(value)).is_err());
        assert!(!out.exists());
    }
    fs::write(input.as_path(), b"%PDF-1.7\ntruncated").unwrap();
    assert!(execute(&input, &out, Target::Widest).is_err());
    assert!(!out.exists());
}

#[test]
fn height_and_paper_use_rotated_visible_bounds() {
    let temp = tempdir().unwrap();
    let source = mixed(temp.path());
    for (i, mode) in [
        Target::Height(127.),
        Target::Paper {
            width: 127.,
            height: 254.,
            orientation: 0,
        },
    ]
    .into_iter()
    .enumerate()
    {
        let out = temp.path().join(format!("s{i}.pdf"));
        execute(&source, &out, mode).unwrap();
        let doc = Document::open(&out).unwrap();
        for page in 0..4 {
            let (w, h) = doc.size(page).unwrap();
            if i == 0 {
                assert!((h - 360.).abs() < 0.01);
            } else if page == 0 {
                assert_eq!((w, h), (360., 720.));
            } else {
                assert_eq!((w, h), (720., 360.));
            }
        }
    }
}
