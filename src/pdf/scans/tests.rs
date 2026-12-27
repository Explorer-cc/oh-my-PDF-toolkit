use super::*;
use std::fs;
use tempfile::tempdir;

#[test]
fn multi_document_deskew_continues_after_invalid_input_and_keeps_previous_output() {
    let dir = tempdir().unwrap();
    let good = dir.path().join("原始.pdf");
    let existing = dir.path().join("原始_校正.pdf");
    let bad = dir.path().join("异常.pdf");
    fs::write(&bad, b"not pdf").unwrap();
    fs::write(&existing, b"preserve").unwrap();
    fixture::pdf(&good, &[(40, 20, "0 0 20 10 re f")]);
    let (failed, details) = deskew_batch(&[bad, good], dir.path(), settings(Kind::Deskew));
    assert!(failed && details.contains("异常.pdf"), "{details}");
    assert_eq!(fs::read(existing).unwrap(), b"preserve");
    let output = dir.path().join("原始_校正 (2).pdf");
    assert_eq!(
        Document::open(&output).unwrap().size(0).unwrap(),
        (40., 20.)
    );
}

#[test]
fn crop_uses_visible_sides_on_rotated_pages() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("page.pdf");
    let rotated = dir.path().join("rotated.pdf");
    let out = dir.path().join("out.pdf");
    fixture::pdf(&source, &[(160, 80, "1 0 0 rg 0 0 80 40 re f")]);
    let status = crate::pdf::qpdf_command()
        .unwrap()
        .arg(&source)
        .arg("--rotate=+90:1")
        .arg(&rotated)
        .status()
        .unwrap();
    assert!(status.success());
    let mut opts = settings(Kind::Crop);
    opts.crop_boxes
        .insert(0, Region::new([0., 0., 0.5, 0.5]).unwrap());
    save(&rotated, &out, &opts).unwrap();
    let doc = Document::open(&out).unwrap();
    assert_eq!(doc.size(0).unwrap(), (40., 80.));
    assert_eq!(
        doc.render_at_dpi(0, 72).unwrap().get_pixel(10, 20).0,
        [255, 0, 0]
    );
}

#[test]
fn automatic_deskew_rebuilds_only_the_slanted_pages() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("mixed.pdf");
    let output = dir.path().join("aligned.pdf");
    let mut slanted = String::from("q 1 0.044 0 1 0 0 cm ");
    for y in (14..132).step_by(8) {
        slanted.push_str(&format!("15 {y} 148 1 re f "));
    }
    slanted.push('Q');
    fixture::pdf(
        &input,
        &[
            (
                180,
                160,
                "0 0 180 90 re f BT /F1 11 Tf 10 105 Td (Keep me) Tj ET",
            ),
            (180, 160, &slanted),
            (80, 65, ""),
        ],
    );
    let mut s = settings(Kind::Deskew);
    s.values.insert("auto", 1);
    let msg = save(&input, &output, &s).unwrap();
    assert!(msg.contains("自动校正 1 页"), "{msg}");
    let doc = Document::open(&output).unwrap();
    assert_eq!(doc.len(), 3);
    assert!(
        doc.page(0)
            .unwrap()
            .text()
            .unwrap()
            .all()
            .contains("Keep me")
    );
    assert_eq!(doc.size(2).unwrap(), (80., 65.));
}

use crate::pdf::fixture;

fn settings(kind: Kind) -> Settings {
    let mut s = Settings::new(kind);
    s.values.insert("dpi", 144);
    s.values.insert("threshold", 245);
    s
}

#[test]
fn redaction_rebuilds_pixels_drops_hidden_text_and_never_overwrites_output() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("原件.pdf");
    fixture::pdf(
        &src,
        &[
            (
                150,
                80,
                "BT /F1 24 Tf 10 50 Td (Secret) Tj ET 0 0 30 20 re f",
            ),
            (80, 80, ""),
        ],
    );
    let output = dir.path().join("脱敏.pdf");
    let mut s = settings(Kind::Redact);
    assert!(save(&src, &output, &s).is_err());
    assert!(!output.exists());
    s.masks.insert(
        0,
        vec![
            Region::new([0., 0., 0.9, 0.5]).unwrap(),
            Region::new([0.9, 0.9, 1., 1.]).unwrap(),
        ],
    );
    s.values.insert("r", 255);
    save(&src, &output, &s).unwrap();
    assert!(save(&src, &output, &s).is_err());
    assert!(!String::from_utf8_lossy(&fs::read(&output).unwrap()).contains("Secret"));
    let doc = Document::open(&output).unwrap();
    assert_eq!(doc.len(), 2);
    assert!(doc.page(0).unwrap().text().unwrap().all().trim().is_empty());
    let image = doc.render_at_dpi(0, 144).unwrap();
    assert_eq!(image.get_pixel(20, 20).0, [255, 0, 0]);
    assert_eq!(image.get_pixel(280, 150).0, [255, 0, 0]);
    assert_eq!(image.get_pixel(20, 150).0, [0; 3]);
    assert_eq!(
        doc.render_at_dpi(1, 144).unwrap().get_pixel(20, 20).0,
        [255; 3]
    );
}

#[test]
fn crop_preserves_selectable_text_and_outputs_the_requested_size() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("original.pdf");
    fixture::pdf(&src, &[(200, 100, "BT /F1 16 Tf 65 40 Td (Hello) Tj ET")]);
    let mut s = settings(Kind::Crop);
    s.crop_boxes
        .insert(0, Region::new([0.25, 0.25, 0.75, 0.75]).unwrap());
    let out = dir.path().join("cropped.pdf");
    save(&src, &out, &s).unwrap();
    {
        let doc = Document::open(&out).unwrap();
        assert_eq!(doc.size(0).unwrap(), (100., 50.));
        assert!(doc.page(0).unwrap().text().unwrap().all().contains("Hello"));
    }
    let out = dir.path().join("fixed.pdf");
    s.values.insert("fit", 3);
    save(&src, &out, &s).unwrap();
    {
        let doc = Document::open(&out).unwrap();
        let (w, h) = doc.size(0).unwrap();
        assert!((w - 595.276).abs() < 0.05 && (h - 841.89).abs() < 0.05);
        assert!(doc.page(0).unwrap().text().unwrap().all().contains("Hello"));
    }
    let out = dir.path().join("pixels.pdf");
    s.values.insert("fit", 0);
    s.values.insert("raster", 1);
    save(&src, &out, &s).unwrap();
    let doc = Document::open(&out).unwrap();
    assert_eq!(doc.size(0).unwrap(), (100., 50.));
    assert!(doc.page(0).unwrap().text().unwrap().all().trim().is_empty());
}

#[test]
fn deskew_has_a_peak_at_the_correct_angle_and_rejects_blank_samples() {
    let mut image = RgbImage::from_pixel(550, 400, Rgb([255; 3]));
    assert_eq!(filters::correction(&image), None);
    for x in 50..490 {
        let offset = (x as f32 * 2.5_f32.to_radians().tan()).round() as u32;
        for y in (45..340).step_by(23) {
            for line in 0..3 {
                image.put_pixel(x, y + offset + line, Rgb([0; 3]));
            }
        }
    }
    let angle = filters::correction(&image).unwrap();
    assert!((angle + 2.5).abs() <= 0.15, "{angle}");
}
#[test]
fn adjustment_stack_and_per_page_simulation_are_deterministic() {
    let mut opts = settings(Kind::Enhance);
    let img = RgbImage::from_fn(70, 30, |x, _| {
        if x < 35 {
            Rgb([200, 190, 210])
        } else {
            Rgb([12, 10, 0])
        }
    });
    opts.values.extend([
        ("invert", 1),
        ("black", 1),
        ("bw", 128),
        ("gray", 1),
        ("sharp", 1),
        ("smooth", 1),
    ]);
    let result = filters::enhance(img.clone(), &opts);
    assert_eq!(result.get_pixel(2, 3).0, [0; 3]);
    assert_eq!(result.get_pixel(50, 3).0, [255; 3]);
    let mut opts = settings(Kind::Simulate);
    opts.values.extend([
        ("jitter", 5),
        ("paper", 40),
        ("grain", 30),
        ("shade", 10),
        ("border", 5),
    ]);
    let (a, hint) = filters::simulate(img.clone(), 0, &opts);
    assert_eq!((a.clone(), hint), filters::simulate(img.clone(), 0, &opts));
    assert_ne!(a, filters::simulate(img, 1, &opts).0);
}
