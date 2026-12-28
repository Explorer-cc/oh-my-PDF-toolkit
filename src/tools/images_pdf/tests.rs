use image::{Rgb, RgbImage, Rgba, RgbaImage};

use crate::pdf::page_edit::{Page, save_images};
use crate::pdf::render::Document;

#[test]
fn preview_checks_full_canvas_even_when_thumbnail_is_small() {
    use crate::pdf::page_edit::images::{Layout, paper_dpi_limit, render};
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("sample.png");
    RgbImage::new(90, 60).save(&image).unwrap();
    for paper in [[210., 297.], [297., 210.], [300., 460.]] {
        let limit = paper_dpi_limit(paper);
        let mut layout = Layout {
            paper: Some(paper),
            dpi: limit,
            ..Default::default()
        };
        assert!(render(&image, 0, &layout, Some(300)).is_ok());
        layout.dpi += 1;
        for thumb in [Some(300), None] {
            let e = render(&image, 0, &layout, thumb).unwrap_err();
            assert!(e.contains(&format!("{limit} DPI")), "{e}");
        }
    }
    assert_eq!(paper_dpi_limit([50., 50.]), 1200);
}

#[test]
fn moved_jpeg_precedes_png_with_original_proportions_and_white_transparency() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("landscape.png");
    let jpeg = dir.path().join("portrait.jpg");
    RgbaImage::from_fn(64, 32, |x, y| {
        if y >= 16 {
            Rgba([0, 0, 255, 255])
        } else if x < 32 {
            Rgba([255, 0, 0, 128])
        } else {
            Rgba([0, 0, 0, 0])
        }
    })
    .save(&png)
    .unwrap();
    RgbImage::from_pixel(32, 64, Rgb([22u8, 156, 80]))
        .save(&jpeg)
        .unwrap();
    let mut images = Page::open(png, true, 0).unwrap();
    images.extend(Page::open(jpeg, true, 1).unwrap());
    images.swap(0, 1);
    let output = dir.path().join("ordered.pdf");
    save_images(&images, &output, &Default::default()).unwrap();

    let pdf = Document::open(&output).unwrap();
    assert_eq!(pdf.len(), 2);
    assert_eq!(pdf.size(0).unwrap(), (24.0, 48.0));
    assert_eq!(pdf.size(1).unwrap(), (48.0, 24.0));
    let portrait = pdf.render(0, 32, 64).unwrap();
    let color = portrait.get_pixel(16, 32).0;
    assert!(
        color
            .iter()
            .zip([22, 156, 80])
            .all(|(&a, b)| a.abs_diff(b) <= 3),
        "{color:?}"
    );
    let landscape = pdf.render(1, 64, 32).unwrap();
    assert_eq!(landscape.get_pixel(16, 8).0, [255, 127, 127]);
    assert_eq!(landscape.get_pixel(48, 8).0, [255; 3]);
    assert_eq!(landscape.get_pixel(16, 24).0, [0, 0, 255]);
}

#[test]
fn export_rejects_output_aliasing_an_image() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("original.png");
    RgbImage::new(3, 2).save(&image).unwrap();
    let before = std::fs::read(&image).unwrap();
    let alias = dir.path().join("alias.pdf");
    std::fs::hard_link(&image, &alias).unwrap();
    assert!(
        save_images(
            &Page::open(image, true, 0).unwrap(),
            &alias,
            &Default::default()
        )
        .is_err()
    );
    assert_eq!(std::fs::read(&alias).unwrap(), before);
}

#[test]
fn fixed_paper_fits_rotated_content_and_keeps_margins() {
    use crate::pdf::page_edit::images::{Layout, render};
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("wide.png");
    RgbImage::from_pixel(44, 22, Rgb([255u8, 0, 0]))
        .save(&input)
        .unwrap();
    let mut layout = Layout {
        paper: Some([50.8, 50.8]),
        margin: [2.54; 4],
        dpi: 100,
        ..Default::default()
    };
    let (img, w, h) = render(&input, 90, &layout, None).unwrap();
    assert_eq!((w, h), (144., 144.));
    assert_eq!(img.dimensions(), (200, 200));
    assert_eq!(img.get_pixel(100, 100).0, [255, 0, 0]);
    assert_eq!(img.get_pixel(20, 100).0, [255; 3]);
    assert_eq!(img.get_pixel(100, 5).0, [255; 3]);
    layout.fit = 1;
    let (img, _, _) = render(&input, 90, &layout, None).unwrap();
    assert_eq!(img.get_pixel(20, 100).0, [255, 0, 0]);
    layout.margin = [30.; 4];
    assert!(render(&input, 0, &layout, None).is_err());
}

#[test]
fn mixed_merge_places_image_on_a4_between_pages() {
    use crate::pdf::{MergeInput, page_edit::mix};
    let tmp = tempfile::tempdir().unwrap();
    let pdf = tmp.path().join("three.pdf");
    std::fs::write(&pdf, include_bytes!("../page_tools/testdata/labels.pdf")).unwrap();
    let input = tmp.path().join("wide.png");
    RgbImage::from_pixel(150, 60, Rgb([0u8, 0, 255]))
        .save(&input)
        .unwrap();
    let out = tmp.path().join("mixed.pdf");
    mix(
        &[
            MergeInput {
                path: pdf.clone(),
                pages: "1".into(),
            },
            MergeInput {
                path: input,
                pages: String::new(),
            },
            MergeInput {
                path: pdf,
                pages: "3".into(),
            },
        ],
        &out,
        &[],
        false,
    )
    .unwrap();
    let doc = Document::open(&out).unwrap();
    assert_eq!(doc.len(), 3);
    let (w, h) = doc.size(1).unwrap();
    assert!((w - 595.2756).abs() < 0.01 && (h - 841.8898).abs() < 0.01);
    let pic = doc.render(1, 210, 297).unwrap();
    assert_eq!(pic.get_pixel(105, 120).0, [0, 0, 255]);
    assert_eq!(pic.get_pixel(105, 20).0, [255; 3]);
}
