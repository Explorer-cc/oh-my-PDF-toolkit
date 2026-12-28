use super::*;
use std::{fmt::Write as _, fs, path::Path};

// Real, classic-xref PDF with a flat shade unique to each page. The optional
// /Rotate is metadata, not pre-rotated pixels, so it exercises both PDF APIs.
fn source(path: &Path, width: u32, height: u32, rotations: &[u16]) {
    let kids = (0..rotations.len())
        .map(|i| format!("{} 0 R", 3 + 2 * i))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!(
            "<< /Type /Pages /Count {} /Kids [{kids}] >>",
            rotations.len()
        ),
    ];
    for (i, rotation) in rotations.iter().enumerate() {
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Resources << >> /Rotate {rotation} /Contents {} 0 R >>", 4 + 2 * i));
        let g = (i + 1) as f64 / 16.0;
        let paint = format!("{g} {g} {g} rg 0 0 {width} {height} re f\n");
        objects.push(format!(
            "<< /Length {} >>\nstream\n{paint}endstream",
            paint.len()
        ));
    }
    let mut content = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(content.len());
        writeln!(content, "{} 0 obj\n{obj}\nendobj", i + 1).unwrap();
    }
    let xref = content.len();
    let size = offsets.len() + 1;
    writeln!(content, "xref\n0 {size}\n0000000000 65535 f ").unwrap();
    for offset in offsets {
        writeln!(content, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        content,
        "trailer\n<< /Root 1 0 R /Size {size} >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    fs::write(path, content).unwrap();
}

fn grid(doc: &Document, cols: usize, rows: usize, fixed_a4: bool, pages: &str) -> Book {
    Book::new(
        doc,
        Settings {
            gap_mm: 0.0,
            cols,
            rows,
            fixed_a4,
            pages: pages.into(),
        },
    )
    .unwrap()
}

fn shade(pixel: &[u8], page: Option<usize>) {
    let gray = page.map_or(255, |n| (n as f64 * 255.0 / 16.0).round() as u8);
    assert!(
        pixel[..3].iter().all(|c| c.abs_diff(gray) <= 3),
        "expected page {page:?} ≈ {gray}, got {pixel:?}"
    );
}

#[test]
fn saving_fifteen_pages_writes_two_complete_rectangular_sheets() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("15.pdf");
    let saved = temp.path().join("sheets.pdf");
    source(&path, 30, 20, &[0; 15]);
    {
        let doc = Document::open(&path).unwrap();
        grid(&doc, 4, 3, false, "")
            .save(&doc, &path, SourceStamp::read(&path).unwrap(), &saved)
            .unwrap();
    }
    let doc = Document::open(&saved).unwrap();
    assert_eq!(doc.len(), 2);
    for sheet in 0..2 {
        let (w, h) = doc.size(sheet).unwrap();
        assert!((w - 120.0).abs() < 0.1 && (h - 60.0).abs() < 0.1);
        let bitmap = doc.render(sheet, 240, 120).unwrap();
        for n in 0..12 {
            let page = 12 * sheet + n + 1;
            let x = (n % 4) as u32 * 60 + 30;
            let y = (n / 4) as u32 * 40 + 20;
            shade(&bitmap.get_pixel(x, y).0, (page <= 15).then_some(page));
        }
        // The canvas corners are not cut or tinted like interface cards.
        shade(&bitmap.get_pixel(1, 1).0, Some(12 * sheet + 1));
        shade(&bitmap.get_pixel(238, 118).0, (sheet == 0).then_some(12));
    }
}

#[test]
fn copying_uses_the_current_sheet_and_original_pages_after_a_window_shrink() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("15.pdf");
    source(&path, 30, 20, &[0; 15]);
    let doc = Document::open(&path).unwrap();
    let book = grid(&doc, 4, 3, false, "");
    let preview = |width, height| {
        book.render(&doc, 1, Resolution::Preview { width, height })
            .unwrap()
            .0
    };
    let large = preview(700., 400.);
    let before = copy_image(&book, &doc, 1).unwrap();
    let small = preview(70., 40.);
    let after = copy_image(&book, &doc, 1).unwrap();
    assert!(small.width() < large.width());
    assert_eq!((before.width, before.height), (240, 120));
    assert_eq!((after.width, after.height), (240, 120));
    assert_eq!(before.bytes, after.bytes);
    for n in 0..12 {
        let x = (n % 4) * 60 + 30;
        let y = (n / 4) * 40 + 20;
        let offset = (y * after.width + x) * 4;
        shade(&after.bytes[offset..offset + 4], (n < 3).then_some(13 + n));
        assert_eq!(after.bytes[offset + 3], 255);
    }
}

#[test]
fn custom_selection_keeps_ranges_reordering_and_repeated_pages() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("order.pdf");
    source(&path, 30, 20, &[0; 9]);
    let doc = Document::open(&path).unwrap();
    let book = grid(&doc, 3, 2, false, "5,2,8–9,2");
    let (image, _, _) = book.render(&doc, 0, Resolution::Output).unwrap();
    for (n, page) in [Some(5), Some(2), Some(8), Some(9), Some(2), None]
        .into_iter()
        .enumerate()
    {
        shade(
            &image
                .get_pixel((n % 3) as u32 * 60 + 30, (n / 3) as u32 * 40 + 20)
                .0,
            page,
        );
    }
}

#[test]
fn rotated_and_landscape_pages_keep_their_proportions_on_both_papers() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("rotated.pdf");
    let fixed = temp.path().join("a4.pdf");
    source(&path, 60, 30, &[0, 90]);
    {
        let doc = Document::open(&path).unwrap();
        let (image, w, h) = grid(&doc, 2, 1, false, "")
            .render(&doc, 0, Resolution::Output)
            .unwrap();
        assert_eq!((w, h), (120., 60.));
        for (x, y, page) in [
            (55, 15, None),
            (55, 35, Some(1)),
            (140, 10, None),
            (155, 10, Some(2)),
            (205, 110, Some(2)),
            (215, 110, None),
        ] {
            shade(&image.get_pixel(x, y).0, page);
        }
        grid(&doc, 2, 1, true, "")
            .save(&doc, &path, SourceStamp::read(&path).unwrap(), &fixed)
            .unwrap();
    }
    let out = Document::open(&fixed).unwrap();
    let (w, h) = out.size(0).unwrap();
    assert!((w - 595.28).abs() < 0.1 && (h - 841.89).abs() < 0.1);
    let image = out.render(0, 595, 842).unwrap();
    for (x, y, page) in [
        (10, 260, None),
        (10, 360, Some(1)),
        (500, 100, None),
        (500, 260, Some(2)),
        (500, 730, None),
    ] {
        shade(&image.get_pixel(x, y).0, page);
    }
}

#[test]
fn oversized_physical_canvas_can_be_previewed_but_does_not_replace_output() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("large.pdf");
    let output = temp.path().join("existing.pdf");
    source(&path, 12_000, 12_000, &[0]);
    fs::write(&output, b"previous").unwrap();
    let doc = Document::open(&path).unwrap();
    let book = grid(&doc, 1, 1, false, "");
    let (preview, _, _) = book
        .render(
            &doc,
            0,
            Resolution::Preview {
                width: 60.,
                height: 40.,
            },
        )
        .unwrap();
    shade(&preview.get_pixel(20, 20).0, Some(1));
    assert!(
        book.render(&doc, 0, Resolution::Output)
            .unwrap_err()
            .contains("过大")
    );
    assert!(
        book.save(&doc, &path, SourceStamp::read(&path).unwrap(), &output)
            .is_err()
    );
    assert_eq!(fs::read(output).unwrap(), b"previous");
}

#[test]
fn gaps_and_searchable_text_survive_vector_imposition() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("letters.pdf");
    fs::write(&src, include_bytes!("../page_tools/testdata/labels.pdf")).unwrap();
    let doc = Document::open(&src).unwrap();
    let out = dir.path().join("sheets.pdf");
    let book = Book::new(
        &doc,
        Settings {
            cols: 2,
            rows: 1,
            pages: "1,2".to_owned(),
            gap_mm: 25.4,
            fixed_a4: false,
        },
    )
    .unwrap();
    let (copied, w, h) = book.render(&doc, 0, Resolution::Output).unwrap();
    assert_eq!((w, h), (272., 100.));
    assert!(copied.pixels().enumerate().all(|(idx, p)| {
        let x = idx % 544;
        !(200..344).contains(&x) || p.0 == [255, 255, 255]
    }));
    book.save(&doc, &src, SourceStamp::read(&src).unwrap(), &out)
        .unwrap();
    let result = Document::open(&out).unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result.size(0).unwrap(), (272., 100.));
    let text = result.page(0).unwrap().text().unwrap().all();
    assert!(text.contains('A') && text.contains('B'), "{text}");
}
