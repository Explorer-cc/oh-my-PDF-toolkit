use std::fs;
use image::{Rgb, RgbImage};
use tempfile::tempdir;
use crate::pdf::render::Document;
use super::detection::{is_blank, save, scan, thumbnails};

use crate::pdf::fixture;

#[test]
fn exact_white_fraction_counts_all_three_channels_without_rounding() {
    for channel in 0..3 {
        let mut image = RgbImage::from_pixel(100, 100, Rgb([250, 250, 250]));
        for x in 0..100 { image.get_pixel_mut(x, 0).0[channel] = 249; }
        assert!(is_blank(&image, 250));
        image.get_pixel_mut(0, 1).0[channel] = 249;
        assert!(!is_blank(&image, 250));
    }
}

#[test]
fn preview_only_reports_original_pages_for_the_selected_rgb_cutoff() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("shades.pdf");
    fixture::pdf(&input, &[
        (20, 20, "0 0 20 20 re f"),                  // black
        (20, 20, "0.8 0.8 0.8 rg 0 0 20 20 re f"),   // RGB (204, 204, 204)
        (20, 20, ""),                                // white
        (20, 20, "0 0 20 20 re f"),
        (20, 20, ""),
    ]);
    let original = fs::read(&input).unwrap();
    for (cutoff, removed) in [(0, &[1, 2, 3, 4, 5][..]), (204, &[2, 3, 5]), (205, &[3, 5]), (255, &[3, 5])] {
        let plan = scan(&input, cutoff).unwrap();
        assert_eq!(plan.total, 5);
        assert_eq!(plan.removed, removed, "RGB cutoff {cutoff}");
        assert_eq!(plan.total - plan.kept, removed.len());
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert_eq!(fs::read(&input).unwrap(), original);
}

#[test]
fn thumbnails_show_the_images_of_original_pages_2_3_and_5() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("tints.pdf");
    fixture::pdf(&input, &[
        (40, 20, "0 0 40 20 re f"),
        (40, 20, "1 0.8 0.8 rg 0 0 40 20 re f"),
        (20, 40, "0.8 1 0.8 rg 0 0 20 40 re f"),
        (40, 20, "0 0 40 20 re f"),
        (20, 20, "0.8 0.8 1 rg 0 0 20 20 re f"),
    ]);
    let plan = scan(&input, 204).unwrap();
    let sheet = thumbnails(&plan, 0, 8).unwrap();
    let samples: Vec<_> = sheet.iter().map(|(number, image)| {
        (*number, image.dimensions(), image.get_pixel(image.width() / 2, image.height() / 2).0)
    }).collect();
    assert_eq!(samples, [
        (2, (180, 90), [255, 204, 204]),
        (3, (70, 140), [204, 255, 204]),
        (5, (140, 140), [204, 204, 255]),
    ]);
}

#[test]
fn thumbnail_sheets_limit_images_to_the_selected_size_and_keep_the_remainder() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("fourteen.pdf");
    fixture::pdf(&input, &[(20, 20, ""); 14]);
    let plan = scan(&input, 0).unwrap();
    for (size, sheet, expected) in [(8, 0, 1..=8), (8, 1, 9..=14), (12, 0, 1..=12), (12, 1, 13..=14)] {
        let images = thumbnails(&plan, sheet, size).unwrap();
        assert!(images.iter().map(|(page, _)| *page).eq(expected), "size {size}, sheet {sheet}");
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
    let plan = scan(&input, 250).unwrap();
    assert_eq!(plan.removed, [1, 3]);
    assert_eq!(plan.kept, 2);
    save(&input, &out, &plan).unwrap();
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
    let plan = scan(&input, 250).unwrap();
    assert_eq!(plan.kept, 0);
    assert_eq!(plan.removed, [1, 2]);
    save(&input, &out, &plan).unwrap();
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
    let plan = scan(&input, 250).unwrap();
    assert!(save(&input, &out, &plan).is_err());
    assert!(save(&input, &input, &plan).is_err());
    assert_eq!(fs::read(&out).unwrap(), b"important");
    assert_eq!(fs::read(&input).unwrap(), before);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn changed_source_requires_a_fresh_preview_before_saving() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("edited.pdf");
    let out = dir.path().join("result.pdf");
    fixture::pdf(&input, &[(20, 20, ""), (20, 20, "0 0 20 20 re f")]);
    let old = scan(&input, 250).unwrap();

    // Rewrite with a different size so detection does not depend on timestamp precision.
    fixture::pdf(&input, &[(20, 20, "0 0 20 20 re f")]);
    assert!(thumbnails(&old, 0, 8).unwrap_err().contains("重新预览"));
    assert!(save(&input, &out, &old).unwrap_err().contains("重新预览"));
    assert!(!out.exists());

    let updated = scan(&input, 250).unwrap();
    assert!(thumbnails(&updated, 0, 8).unwrap().is_empty());
    save(&input, &out, &updated).unwrap();
    assert_eq!(Document::open(&out).unwrap().len(), 1);
}

#[test]
fn review_and_threshold_changes_keep_manual_decisions_and_original_pages(){
    use super::detection::{Choices,Options,scan_with};
    let dir=tempdir().unwrap();
    let path=dir.path().join("scan.pdf");
    fixture::pdf(&path,&[
        (100,100,"0 0 100 3 re f"),
        (100,100,""),
        (100,100,"BT /F1 9 Tf 48 48 Td (1) Tj ET"),
        (100,100,"0 0 100 100 re f")
    ]);
    let mut options=Options{ratio:9900,ignore:5,text:true,..Options::default()};
    let mut plan=scan_with(&path,options,Choices::default()).unwrap();
    assert_eq!(plan.removed,[1,2]);
    plan.mark(2);
    assert_eq!(plan.removed,[1]);
    options.ignore=0;
    options.ratio=9700;
    let mut plan=scan_with(&path,options,plan.choices).unwrap();
    assert_eq!(plan.removed,[1]);
    plan.mark(-1);
    assert_eq!(plan.removed,[2]);
    plan.mark(0);
    assert_eq!(plan.removed,[1,2]);
    let out=dir.path().join("final.pdf");
    save(&path,&out,&plan).unwrap();
    assert_eq!(Document::open(&out).unwrap().len(),2);
}

#[test]
fn fractional_percent_is_not_rounded_and_denoise_is_optional(){
    use super::detection::{Options,classify};
    let mut img=RgbImage::from_pixel(100,100,Rgb([255;3]));
    img.put_pixel(5,5,Rgb([236;3]));
    let strict=Options{ratio:10000,..Options::default()};
    assert!(!classify(&img,strict));
    assert!(classify(&img,Options{ratio:9999,..strict}));
    assert!(classify(&crate::pdf::scans::mean(&img),strict));
}
