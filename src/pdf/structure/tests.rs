use super::{
    compression::{Mode, Options},
    outlines::Entry,
    *,
};
use std::fs;

fn fixture(dir: &Path) -> PathBuf {
    let input = dir.join("原始.pdf");
    fs::write(
        &input,
        include_bytes!("../../tools/page_tools/testdata/labels.pdf"),
    )
    .unwrap();
    input
}

fn chapters() -> Vec<Entry> {
    [("介绍", 1, 1), ("第一节", 2, 2), ("结尾", 3, 1)]
        .into_iter()
        .map(|(title, page, level)| Entry {
            title: title.into(),
            page,
            level,
            rgb: [230, 45, 128],
            flags: 3,
            open: level == 1 && page == 1,
            ..Default::default()
        })
        .collect()
}

#[test]
fn outlines_keep_hierarchy_and_styles_and_export_separate_chapters() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let annotated = dir.path().join("含书签.pdf");
    let entries = chapters();
    outlines::save(&src, &annotated, &entries).unwrap();
    let (n, stored) = outlines::load(&annotated).unwrap();
    assert_eq!(n, 3);
    for (entry, expected) in stored.iter().zip(&entries) {
        assert_eq!(
            (
                &entry.title,
                entry.level,
                entry.page,
                entry.flags,
                entry.rgb
            ),
            (
                &expected.title,
                expected.level,
                expected.page,
                expected.flags,
                expected.rgb
            )
        );
    }
    assert_eq!(stored.len(), 3);
    assert_eq!(outlines::section(&stored, 0, n), Some((1, 2)));
    assert_eq!(outlines::section(&stored, 1, n), Some((2, 2)));
    let plan = outlines::Chapters {
        selected: vec![true, true, false],
        numbered: true,
        hierarchy: true,
    };
    let report = outlines::split(&annotated, dir.path(), &stored, &plan).unwrap();
    assert!(report.starts_with("成功 2"), "{report}");
    assert_eq!(Pdf::read(&dir.path().join("01 介绍.pdf")).unwrap().len(), 2);
    assert_eq!(
        Pdf::read(&dir.path().join("02 介绍 - 第一节.pdf"))
            .unwrap()
            .len(),
        1
    );
    let clean = dir.path().join("clean.pdf");
    outlines::save(&annotated, &clean, &[]).unwrap();
    assert!(outlines::load(&clean).unwrap().1.is_empty());
    assert!(outlines::save(&src, &annotated, &[]).is_err());
}

#[test]
fn remap_to_remaining_pages_after_removal() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let marked = dir.path().join("with.pdf");
    outlines::save(&src, &marked, &chapters()).unwrap();
    let subset = dir.path().join("subset.pdf");
    super::super::merge(
        &[super::super::MergeInput {
            path: src,
            pages: "1,3".into(),
        }],
        &subset,
    )
    .unwrap();
    restore_bookmarks(&marked, &subset, &[1, 3]).unwrap();
    assert_eq!(
        outlines::load(&subset)
            .unwrap()
            .1
            .iter()
            .map(|e| e.page)
            .collect::<Vec<_>>(),
        [1, 2, 2]
    );
}

#[test]
fn parse_txt_json_and_reject_invalid_targets() {
    let dir = tempfile::tempdir().unwrap();
    let json = dir.path().join("书签.json");
    let txt = dir.path().join("书签.txt");
    outlines::export(&json, &chapters()).unwrap();
    assert_eq!(outlines::read_import(&json, 3).unwrap(), chapters());
    assert!(outlines::read_import(&json, 2).is_err());
    fs::write(&txt, "\u{feff}第一章 绪论 1\n    第一节 内容 2\n第二章 3\n").unwrap();
    let items = outlines::read_import(&txt, 3).unwrap();
    assert_eq!(items[1].level, 2);
    assert_eq!(items[0].title, "第一章 绪论");
    assert!(outlines::read_import(&txt, 1).is_err());
}

#[test]
fn metadata_create_individual_clear_and_remove_all() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let a = dir.path().join("a.pdf");
    let b = dir.path().join("b.pdf");
    let c = dir.path().join("c.pdf");
    let mut changes = info::Changes {
        clear: false,
        fields: [Some("中文 Title R".into()), Some("甲".into()), None, None],
    };
    info::save(&src, &a, &changes).unwrap();
    let meta = info::inspect(&a).unwrap();
    assert_eq!(meta.values, ["中文 Title R", "甲", "", ""]);
    changes.fields = [None, Some("".into()), None, None];
    info::save(&a, &b, &changes).unwrap();
    assert_eq!(
        info::inspect(&b).unwrap().values,
        ["中文 Title R", "", "", ""]
    );
    changes.clear = true;
    info::save(&b, &c, &changes).unwrap();
    let doc = Pdf::read(&c).unwrap();
    assert_eq!(doc.len(), 3);
    assert!(doc.trailer()["/Info"].is_null());
}

#[test]
fn raster_compression_checks_all_page_sizes_before_rendering() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("mixed.pdf");
    let output = dir.path().join("compressed.pdf");
    crate::pdf::fixture::pdf(&input, &[(100, 100, ""), (595, 842, "")]);
    for bytes in [None, Some(1_048_576)] {
        let error = compression::compress(
            &input,
            &output,
            Options {
                mode: Mode::Raster,
                level: 1,
                dpi: 1200,
                bytes,
            },
        )
        .unwrap_err();
        assert!(error.contains("875 DPI"), "{error}");
        assert!(!output.exists());
    }
    // The longest edge can be the limiting factor on very narrow sheets.
    crate::pdf::fixture::pdf(&input, &[(72, 7200, "")]);
    let doc = crate::pdf::render::Document::open(&input).unwrap();
    assert_eq!(doc.large_dpi_limit().unwrap(), 327);
}

#[test]
fn compression_keeps_bookmarks_target_failure_and_vector_text() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let marked = dir.path().join("with.pdf");
    outlines::save(&src, &marked, &chapters()).unwrap();
    for mode in [Mode::Lossless, Mode::Smart, Mode::Raster] {
        let result = dir.path().join(format!("{mode:?}.pdf"));
        let opts = Options {
            mode,
            level: 1,
            dpi: 96,
            bytes: Some(1),
        };
        let note = compression::compress(&marked, &result, opts).unwrap();
        assert!(note.contains("未达到"), "{note}");
        let (pages, items) = outlines::load(&result).unwrap();
        assert_eq!(pages, 3);
        assert_eq!(items.len(), 3);
        assert_eq!(items[1].rgb, [230, 45, 128]);
        let doc = crate::pdf::render::Document::open(&result).unwrap();
        assert_eq!(doc.size(0).unwrap(), (100., 100.));
        let text = doc.page(0).unwrap().text().unwrap().all();
        assert_eq!(text.is_empty(), mode == Mode::Raster);
        assert!(doc.render(1, 80, 80).unwrap().pixels().any(|p| p[0] < 180));
    }
}

#[test]
fn chapter_boundaries_skip_folders_and_guard_against_duplicate_names() {
    let dir = tempfile::tempdir().unwrap();
    let mut items = chapters();
    items[0].page = 0;
    items[1].page = 1;
    items[2].page = 0;
    items.push(Entry {
        title: "下一个章节".into(),
        level: 2,
        page: 3,
        ..Default::default()
    });
    assert_eq!(outlines::section(&items, 0, 3), Some((1, 2)));
    assert_eq!(outlines::section(&items, 1, 3), Some((1, 2)));
    assert_eq!(outlines::section(&items, 2, 3), Some((3, 3)));
    let src = fixture(dir.path());
    let marked = dir.path().join("marked.pdf");
    let mut titles = chapters();
    for entry in &mut titles {
        entry.title = "同名".into();
    }
    outlines::save(&src, &marked, &titles).unwrap();
    let (_, loaded) = outlines::load(&marked).unwrap();
    let plan = outlines::Chapters {
        selected: vec![true, true, true],
        numbered: false,
        hierarchy: false,
    };
    let report = outlines::split(&marked, dir.path(), &loaded, &plan).unwrap();
    assert!(report.starts_with("成功 3"), "{report}");
    assert!(dir.path().join("同名 (3).pdf").is_file());
}

#[test]
fn intelligent_compression_uses_the_original_when_already_within_limit() {
    let dir = tempfile::tempdir().unwrap();
    let input = fixture(dir.path());
    let output = dir.path().join("small.pdf");
    let opts = Options {
        mode: Mode::Smart,
        level: 1,
        dpi: 150,
        bytes: Some(1_048_576),
    };
    compression::compress(&input, &output, opts).unwrap();
    assert_eq!(fs::read(&input).unwrap(), fs::read(&output).unwrap());
    assert!(compression::compress(&input, &output, opts).is_err());
}

#[test]
fn jpeg_trials_find_a_size_that_fits_and_keep_dimensions() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scan.pdf");
    crate::pdf::raster_pdf::write_pages(&input, 1, |_| {
        let rgb = image::RgbImage::from_fn(320, 240, |x, y| {
            image::Rgb([
                (x * 37 + y * 5) as u8,
                (y * 47 + x * 7) as u8,
                (x * y * 13) as u8,
            ])
        });
        Ok((rgb, 320., 240.))
    })
    .unwrap();
    let output = dir.path().join("smaller.pdf");
    let opts = Options {
        mode: Mode::Raster,
        level: 1,
        dpi: 72,
        bytes: Some(34_000),
    };
    let status = compression::compress(&input, &output, opts).unwrap();
    assert!(fs::metadata(&output).unwrap().len() <= 34_000, "{status}");
    assert_eq!(
        crate::pdf::render::Document::open(&output)
            .unwrap()
            .size(0)
            .unwrap(),
        (320., 240.)
    );
}

#[test]
fn bookmark_roundtrip_keeps_page_view_and_web_link_after_remapping() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let mut items = chapters();
    items[0].page = 3;
    items[0].view = vec![json!("/XYZ"), json!(12), json!(63), Value::Null];
    items[1].page = 0;
    items[1].uri = Some("https://example.org/guide#2".into());
    let with = dir.path().join("with.pdf");
    outlines::save(&src, &with, &items).unwrap();
    let reduced = dir.path().join("subset.pdf");
    super::super::merge(
        &[super::super::MergeInput {
            path: src,
            pages: "1,3".into(),
        }],
        &reduced,
    )
    .unwrap();
    restore_bookmarks(&with, &reduced, &[1, 3]).unwrap();
    let (pages, restored) = outlines::load(&reduced).unwrap();
    assert_eq!(restored[0].page, 2);
    assert_eq!(restored[0].view, items[0].view);
    assert_eq!(restored[1].uri, items[1].uri);
    let json = dir.path().join("outlines.json");
    outlines::export(&json, &restored).unwrap();
    assert_eq!(outlines::read_import(&json, pages).unwrap(), restored);
    items[1].uri = Some("file:///example".into());
    assert!(outlines::validate(&items, 3).is_err());
}
