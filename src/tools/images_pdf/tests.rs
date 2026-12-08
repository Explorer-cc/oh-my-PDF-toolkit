use image::{Rgb, RgbImage, Rgba, RgbaImage};

use super::{Images, export};
use crate::pdf::render::Document;

#[test]
fn moved_jpeg_precedes_png_with_original_proportions_and_white_transparency() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("landscape.png");
    let jpeg = dir.path().join("portrait.jpg");
    RgbaImage::from_fn(64, 32, |x, y| {
        if y >= 16 { Rgba([0, 0, 255, 255]) }
        else if x < 32 { Rgba([255, 0, 0, 128]) }
        else { Rgba([0, 0, 0, 0]) }
    }).save(&png).unwrap();
    RgbImage::from_pixel(32, 64, Rgb([22u8, 156, 80])).save(&jpeg).unwrap();
    let images = Images::default();
    images.append(vec![png, jpeg]);
    images.move_file(1, 0);
    let output = dir.path().join("ordered.pdf");
    export::save(&images.paths.borrow(), &output).unwrap();

    let pdf = Document::open(&output).unwrap();
    assert_eq!(pdf.len(), 2);
    assert_eq!(pdf.size(0).unwrap(), (24.0, 48.0));
    assert_eq!(pdf.size(1).unwrap(), (48.0, 24.0));
    let portrait = pdf.render(0, 32, 64).unwrap();
    let color = portrait.get_pixel(16, 32).0;
    assert!(color.iter().zip([22, 156, 80]).all(|(&a, b)| a.abs_diff(b) <= 3), "{color:?}");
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
    assert!(export::save(&[image], &alias).is_err());
    assert_eq!(std::fs::read(&alias).unwrap(), before);
}
