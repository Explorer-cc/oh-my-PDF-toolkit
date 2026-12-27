use super::*;
use crate::pdf::render::Document;
use tempfile::tempdir;
const LABELS: &[u8] = include_bytes!("../../tools/page_tools/testdata/labels.pdf");
fn numbers() -> Numbering {
    Numbering {
        format: 0,
        template: "{num} / {total}".into(),
        first: 2,
        start: 1,
        anchor: 8,
        mx: 3,
        my: 3,
        mirror: true,
        prefix: "CN-".into(),
        suffix: "-X".into(),
        digits: 4,
    }
}
fn style() -> Style {
    Style {
        font: String::new(),
        color: "#FF0000".into(),
        size: 10,
        angle: 0,
        bold: false,
    }
}
#[test]
fn bates_offset_ignores_cover_and_respects_padding() {
    let mut n = numbers();
    n.format = 6;
    assert_eq!(n.label(1, 4, 6).unwrap(), "CN-0007-X");
    n.format = 5;
    assert_eq!(n.label(3, 4, 0).unwrap(), "3 / 3");
    assert_eq!(roman(1994).unwrap(), "MCMXCIV");
    assert!(roman(4000).is_err());
}
#[test]
fn numbering_preserves_source_text_skips_cover_and_mirrors_even_pages() {
    let t = tempdir().unwrap();
    let src = t.path().join("页码.pdf");
    std::fs::write(&src, LABELS).unwrap();
    let out = t.path().join("带页码.pdf");
    let job = Job {
        style: style(),
        mode: Mode::Number(numbers()),
    };
    save(&src, &out, &job, 0).unwrap();
    assert!(save(&src, &out, &job, 0).is_err());
    let doc = Document::open(&out).unwrap();
    for i in 0..3 {
        let page = doc.page(i).unwrap();
        assert!(page.text().unwrap().all().contains(['A', 'B', 'C'][i]));
        let image = doc.render(i, 300, 300).unwrap();
        let pixels = image
            .enumerate_pixels()
            .filter(|(_, _, p)| p[0] > 180 && p[1] < 100)
            .collect::<Vec<_>>();
        if i == 0 {
            assert!(pixels.is_empty())
        } else {
            assert!(pixels.len() > 10);
            assert!(
                pixels
                    .iter()
                    .all(|(x, y, _)| *y > 220 && (*x < 150) == (i == 1))
            );
        }
    }
    assert_eq!(std::fs::read(src).unwrap(), LABELS);
}
#[test]
fn alpha_and_page_selection_survive_preview_and_export() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("source.pdf");
    std::fs::write(&src, LABELS).unwrap();
    let out = dir.path().join("out.pdf");
    let img = dir.path().join("watermark.png");
    image::RgbaImage::from_pixel(20, 20, image::Rgba([255, 0, 0, 128]))
        .save(&img)
        .unwrap();
    let m = Watermark {
        pages: "2".into(),
        text: String::new(),
        image: Some(img),
        opacity: 50,
        width: 10,
        x: 0.5,
        y: 0.5,
        below: false,
        tile: false,
        gap: 5,
    };
    let job = Job {
        style: style(),
        mode: Mode::Watermark(m),
    };
    let (preview, count) = preview(&src, &job, 0, 1).unwrap();
    assert_eq!(count, 3);
    save(&src, &out, &job, 0).unwrap();
    let doc = Document::open(&out).unwrap();
    assert_eq!(
        doc.render(1, preview.width(), preview.height()).unwrap(),
        preview
    );
    for i in 0..3 {
        let image = doc.render(i, 100, 100).unwrap();
        let px = image.get_pixel(50, 50);
        if i == 1 {
            assert!((185..=195).contains(&px[1]), "{px:?}")
        } else {
            assert_eq!(px[1], 255);
        }
    }
}

#[test]
fn bottom_right_uses_the_visible_box_for_all_page_rotations() {
    let t = tempdir().unwrap();
    let raw = t.path().join("raw.pdf");
    crate::pdf::fixture::pdf(&raw, &[(250, 180, ""); 4]);
    let src = t.path().join("crop-rotate.pdf");
    let mut pdf = Pdf::edit(&raw).unwrap();
    for i in 0..4 {
        let id = pdf.data["pages"][i]["object"].as_str().unwrap().to_owned();
        let mut page = pdf.dict(&id).clone();
        page["/Rotate"] = json!(90 * i);
        page["/CropBox"] = json!([15, 30, 215, 150]);
        pdf.set(&id, page);
    }
    pdf.write(&src).unwrap();
    let out = t.path().join("out.pdf");
    let job = Job {
        style: style(),
        mode: Mode::Number(Numbering {
            first: 1,
            mirror: false,
            ..numbers()
        }),
    };
    save(&src, &out, &job, 0).unwrap();
    let doc = Document::open(&out).unwrap();
    for i in 0..4 {
        let image = doc.render(i, 400, 400).unwrap();
        let red: Vec<_> = image
            .enumerate_pixels()
            .filter(|(_, _, p)| p[0] > 180 && p[1] < 100)
            .collect();
        assert!(red.len() > 5, "page {i}");
        assert!(
            red.iter()
                .all(|(x, y, _)| *x > image.width() * 3 / 4 && *y > image.height() * 3 / 4),
            "page {i}"
        );
    }
}
