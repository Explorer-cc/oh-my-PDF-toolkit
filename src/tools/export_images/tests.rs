use std::fs;
use super::*;

use crate::pdf::fixture;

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

#[test]
fn matching_scanlines_across_png_and_jpeg_bands_and_high_dpi() {
    let temp=tempfile::tempdir().unwrap();
    let source=temp.path().join("图.pdf");
    fixture::pdf(&source,&[(40,70,""),(31,61,"1 0 0 rg 0 0 31 25 re f 0 1 0 rg 0 25 31 20 re f 0 0 1 rg 0 45 31 16 re f")]);
    let result=batch(&source,temp.path(),Format{dpi:1200,quality:None},"2").unwrap();
    assert_eq!(result.1,1);
    assert!(!result.0.join("page-0001.png").exists());
    let png=image::open(result.0.join("page-0002.png")).unwrap().into_rgb8();
    let expected=Document::open(&source).unwrap().render_at_dpi(1,1200).unwrap();
    assert_eq!(png.dimensions(),expected.dimensions());
    assert!(png.as_raw()==expected.as_raw(),"PNG bands must match an untiled render");
    let result=batch(&source,temp.path(),Format{dpi:1200,quality:Some(94)},"2,2").unwrap();
    assert_eq!(result.1,1);
    let jpg=image::open(result.0.join("page-0002.jpg")).unwrap().into_rgb8();
    assert_eq!(jpg.dimensions(),png.dimensions());
    for y in [5,255,256,257,511,512,768,1005]{
        assert!(jpg.get_pixel(203,y).0.iter().zip(png.get_pixel(203,y).0).all(|(x,b)|x.abs_diff(b)<6));
    }
    assert!(batch(&source,temp.path(),Format{dpi:1200,quality:None},"3").is_err());
}
