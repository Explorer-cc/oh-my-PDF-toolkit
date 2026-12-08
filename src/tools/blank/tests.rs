use std::fs;
use image::Rgb;
use tempfile::tempdir;
use super::*;

#[path = "fixture.rs"]
mod fixture;

#[test]
fn exact_white_fraction_counts_all_three_channels_without_rounding() {
    for channel in 0..3 {
        let mut image = RgbImage::from_pixel(100, 100, Rgb([250, 250, 250]));
        for x in 0..100 { image.get_pixel_mut(x, 0).0[channel] = 249; }
        assert!(is_blank(&image));
        image.get_pixel_mut(0, 1).0[channel] = 249;
        assert!(!is_blank(&image));
    }
}

#[test]
fn original_page_numbers_and_vector_content_survive_threshold_selection() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("input.pdf");
    let out = dir.path().join("out.pdf");
    fixture::pdf(&input, &[
        (100, 100, "0 0 100 1 re f"), // exactly 99% white
        (100, 100, "0 0 100 1 re 0 1 1 1 re f"), // 98.99%
        (100, 100, ""),
        (100, 100, "10 10 30 30 re f BT /F1 18 Tf 10 60 Td (ABC) Tj ET"),
    ]);
    let original = fs::read(&input).unwrap();
    let report = remove_blank(&input, &out).unwrap();
    assert_eq!(report.removed, "1,3");
    assert_eq!(report.kept, 2);
    assert_eq!(fs::read(&input).unwrap(), original);
    let output = fs::read(&out).unwrap();
    let objects = String::from_utf8_lossy(&output);
    assert!(objects.contains("/BaseFont /Helvetica"));
    assert!(!objects.contains("/Subtype /Image"));
    // Open one document at a time; the native engine may serialize document access.
    let before: Vec<_> = {
        let source = Document::open(&input).unwrap();
        [1, 3].map(|i| source.render_at_dpi(i, 144).unwrap()).into()
    };
    let saved = Document::open(&out).unwrap();
    assert_eq!(saved.len(), 2);
    for (i, expected) in before.iter().enumerate() {
        assert_eq!(&saved.render_at_dpi(i, 144).unwrap(), expected);
    }
}

#[test]
fn all_blank_leaves_source_intact_and_never_creates_an_empty_output() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("empty-pages.pdf");
    let out = dir.path().join("result.pdf");
    fixture::pdf(&input, &[(100, 100, ""), (100, 100, "0 0 1 1 re f")]);
    let original = fs::read(&input).unwrap();
    let report = remove_blank(&input, &out).unwrap();
    assert_eq!((report.kept, report.removed.as_str()), (0, "1-2"));
    assert!(!out.exists());
    assert_eq!(fs::read(&input).unwrap(), original);
}

#[test]
fn existing_output_and_source_cannot_be_replaced() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("vector.pdf");
    let out = dir.path().join("existing.pdf");
    fixture::pdf(&input, &[(100, 100, "0 0 30 30 re f")]);
    let before = fs::read(&input).unwrap();
    fs::write(&out, b"important").unwrap();
    assert!(remove_blank(&input, &out).is_err());
    assert!(remove_blank(&input, &input).is_err());
    assert_eq!(fs::read(&out).unwrap(), b"important");
    assert_eq!(fs::read(&input).unwrap(), before);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}
