use std::fs;
use super::*;

#[path = "../blank/fixture.rs"]
mod fixture;

#[test]
fn each_png_contains_the_visible_text_or_vector_at_the_requested_scale() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("演示.pdf");
    fixture::pdf(&source, &[
        (100, 80, "BT /F1 22 Tf 10 32 Td (PDF) Tj ET"),
        (80, 100, "1 0 0 rg 10 10 30 30 re f"),
    ]);
    let (folder, count) = export(&source, dir.path(), 144).unwrap();
    assert_eq!(count, 2);
    let text = image::open(folder.join("page-0001.png")).unwrap().into_rgb8();
    assert_eq!(text.dimensions(), (200, 160));
    assert!(text.pixels().filter(|p| p.0.iter().all(|&v| v < 120)).count() > 80);
    assert_eq!(text.get_pixel(0, 0).0, [255; 3]);
    let vector_path = folder.join("page-0002.png");
    let vector = image::open(&vector_path).unwrap().into_rgb8();
    assert_eq!(vector.dimensions(), (160, 200));
    assert_eq!(vector.get_pixel(50, 150).0, [255, 0, 0]);
    assert_eq!(vector.get_pixel(100, 150).0, [255; 3]);
    fs::write(&vector_path, b"user edit").unwrap();
    let (second, _) = export(&source, dir.path(), 96).unwrap();
    assert_ne!(folder, second);
    assert_eq!(fs::read(&vector_path).unwrap(), b"user edit");
}

#[test]
fn oversized_second_page_removes_partial_export_not_neighboring_files() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("large.pdf");
    let old = dir.path().join("page-0001.png");
    fixture::pdf(&source, &[(80, 100, "0 0 30 30 re f"), (14000, 14000, "")]);
    fs::write(&old, b"original").unwrap();
    let error = export(&source, dir.path(), 150).unwrap_err();
    assert!(error.contains("第 2 页"), "{error}");
    assert_eq!(fs::read(&old).unwrap(), b"original");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}
