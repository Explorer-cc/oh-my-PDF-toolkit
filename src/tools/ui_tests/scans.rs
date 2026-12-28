use super::*;
use crate::pdf::{fixture, page_ops::page_count, render::Document};
use slint::{ComponentHandle, Model};
use std::{fs, path::Path};

pub(super) fn run(t: &Harness) {
    let source = t.path("扫描测试.pdf");
    let mut pages = [(108, 72, ""); 14];
    pages[13].2 = "0 g 18 12 72 48 re f";
    fixture::pdf(&source, &pages);
    blank(t, &source);
    export_images(t, &source);
    for key in ["deskew", "enhance", "simulate", "crop", "redact"] {
        studio(t, key);
    }
    flatten(t, &source);
}

fn blank(t: &Harness, source: &Path) {
    t.open("blank");
    let s = t.ui.global::<crate::BlankState>();
    assert!(!t.enabled("预览空白页"));
    assert!(!t.enabled("按预览另存"));
    t.spins(2);
    t.cancel();
    t.click("选择文件");
    assert!(s.get_source().is_empty());
    t.file(source);
    t.click("选择文件");
    t.click("去噪");
    t.click("保护有文字层的页面");
    assert!(s.get_denoise() && s.get_protect());
    t.click("预览空白页");
    assert_eq!(s.get_sheet_count(), 2, "{}", s.get_message());
    t.combos();
    assert_eq!(s.get_page_size(), 12);
    assert_eq!(s.get_thumbnails().row_count(), 12);
    assert!(!t.enabled("上一组"));
    for n in 1..=13 {
        if n > s.get_page_size() && s.get_sheet() == 0 {
            t.click("下一组");
        }
        t.click(&format!("原第 {n} 页"));
        let row = (n - 1) % s.get_page_size();
        assert!(!s.get_thumbnails().row_data(row as usize).unwrap().checked);
        t.click(&format!("放大第 {n} 页"));
        assert_eq!(s.get_zoom_number(), n);
        t.click("关闭");
        assert!(!t.has("切换勾选"));
    }
    assert_eq!(s.get_sheet(), 1);
    assert!(!t.enabled("下一组"));
    t.click("上一组");
    t.click("全选");
    assert!(s.get_thumbnails().row_data(0).unwrap().checked);
    t.click("全不选");
    assert!(s.get_preview_summary().contains("勾选删除 0 页"));
    t.click("反选");
    assert!(s.get_preview_summary().contains("勾选删除 13 页"));
    t.click("放大第 2 页");
    t.click("切换勾选");
    assert!(!s.get_thumbnails().row_data(1).unwrap().checked);
    t.click("去噪");
    assert!(!s.get_can_save());
    t.click("预览空白页");
    assert!(!s.get_thumbnails().row_data(1).unwrap().checked);
    let output = t.path("保留两页.pdf");
    t.file(&output);
    t.click("选择位置");
    t.click("按预览另存");
    assert!(!s.get_failed(), "{}", s.get_message());
    assert_eq!(page_count(&output).unwrap(), 2);

    let text = t.path("少量文字.pdf");
    fixture::pdf(
        &text,
        &[
            (100, 100, "BT /F1 9 Tf 48 48 Td (1) Tj ET"),
            (100, 100, ""),
            (100, 100, "0 0 100 100 re f"),
        ],
    );
    t.file(&text);
    t.click("选择文件");
    t.click("保护有文字层的页面");
    assert!(!s.get_protect());
    t.click("预览空白页");
    assert_eq!(s.get_thumbnails().row_count(), 2);
    t.click("全选");
    t.click("保护有文字层的页面");
    assert!(!s.get_can_save());
    t.click("预览空白页");
    assert!(
        s.get_preview_summary()
            .contains("文字保护已排除此前勾选的 1 页")
    );
    assert_eq!(s.get_thumbnails().row_count(), 1);
    assert_eq!(s.get_thumbnails().row_data(0).unwrap().number, 2);
    t.click("全选");
    let protected = t.path("文字保留.pdf");
    t.file(&protected);
    t.click("选择位置");
    t.click("按预览另存");
    let doc = Document::open(&protected).unwrap();
    assert_eq!(doc.len(), 2);
    assert_eq!(doc.page(0).unwrap().text().unwrap().all().trim(), "1");
    t.click("保护有文字层的页面");
    t.click("预览空白页");
    assert_eq!(s.get_thumbnails().row_count(), 2);
    assert!(s.get_thumbnails().iter().all(|row| row.checked));
}

fn export_images(t: &Harness, source: &Path) {
    t.open("export_images");
    let s = t.ui.global::<crate::ExportImagesState>();
    assert!(!t.enabled("导出全部页面"));
    t.file(source);
    t.click("选择 PDF");
    assert_eq!(s.get_total(), 14, "{}", s.get_message());
    for n in 1..=14 {
        if n == 9 {
            t.click("下一组");
        }
        let row = (n - 1) % 8;
        let label = format!("勾选第 {n} 页");
        t.click(&label);
        assert!(s.get_thumbnails().row_data(row).unwrap().marked);
        if n != 2 && n != 14 {
            t.click(&label);
        }
        let single = t.path(&format!("单页{n}.png"));
        t.file(&single);
        t.nth("另存", row);
        assert!(!s.get_failed(), "{}", s.get_message());
        assert_eq!(image::image_dimensions(single).unwrap(), (225, 150));
    }
    assert_eq!(s.get_sheet(), 1);
    t.click("上一组");
    assert_eq!(s.get_pages().as_str(), "2,14");
    s.set_pages("15".into());
    t.click("更新预览");
    assert!(s.get_failed());
    s.set_pages("2,14".into());
    t.click("更新预览");
    assert!(s.get_thumbnails().row_data(1).unwrap().marked);

    let dir = t.path("逐页图片");
    fs::create_dir(&dir).unwrap();
    t.file(&dir);
    t.click("选择目录");
    s.set_format(1);
    s.set_resolution(5);
    s.set_custom(72);
    s.set_quality(81);
    t.combos();
    assert_eq!((s.get_format(), s.get_resolution()), (1, 5));
    assert_eq!((s.get_custom(), s.get_quality()), (72, 81));
    assert_eq!(s.get_pages().as_str(), "2,14");
    t.spins(2);
    t.click("导出选中页面");
    assert!(!s.get_failed(), "{}", s.get_message());
    let folder = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
    for file in ["page-0002.jpg", "page-0014.jpg"] {
        assert_eq!(
            image::image_dimensions(folder.join(file)).unwrap(),
            (108, 72)
        );
    }
    t.click("勾选第 2 页");
    t.click("下一组");
    t.click("勾选第 14 页");
    assert!(s.get_pages().is_empty());
    s.set_format(0);
    t.click("导出全部页面");
    assert!(!s.get_failed(), "{}", s.get_message());
    let all = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p != &folder)
        .unwrap();
    assert_eq!(fs::read_dir(&all).unwrap().count(), 14);
    assert!(all.join("page-0014.png").is_file());
}

fn studio(t: &Harness, key: &str) {
    t.open(key);
    let view = || match key {
        "deskew" => t.ui.global::<crate::DeskewState>().get_view(),
        "enhance" => t.ui.global::<crate::EnhanceState>().get_view(),
        "simulate" => t.ui.global::<crate::SimulateState>().get_view(),
        "crop" => t.ui.global::<crate::CropState>().get_view(),
        "redact" => t.ui.global::<crate::RedactState>().get_view(),
        _ => unreachable!(),
    };
    assert!(!t.enabled("另存 PDF"));
    let numbers = view()
        .controls
        .iter()
        .filter(|field| !field.flag && field.choices.row_count() == 0)
        .count();
    t.spins(numbers);
    // Editing the angle or a margin deliberately enters manual mode.
    match key {
        "deskew" => t.click("逐页自动检测"),
        "crop" => t.click("重置为自动检测"),
        _ => {}
    }
    t.file(&t.pdf);
    t.click("选择 PDF");
    assert!(view().ready, "{}", view().status);
    assert_eq!(view().pages, 3);
    assert!(!t.enabled("上一页"));
    t.click("下一页");
    assert_eq!(view().page, 2);
    t.click("上一页");
    assert_eq!(view().page, 1);
    let draw = || {
        t.drag_in("页面框选区域", (0.12, 0.16), (0.82, 0.76));
        t.wait();
    };
    match key {
        "deskew" => {
            t.click("逐页自动检测");
            t.click("裁边并居中");
            t.click("显示参考线");
            assert!(!view().lines);
            let dir = t.path("批量校正");
            fs::create_dir(&dir).unwrap();
            t.files(&[&t.pdf]);
            t.file(&dir);
            t.click("批量自动校正…");
            assert!(!view().failed, "{}", view().status);
            let path = fs::read_dir(dir).unwrap().next().unwrap().unwrap().path();
            assert_eq!(page_count(&path).unwrap(), 3);
        }
        "enhance" => {
            for label in ["转为灰度", "锐化边缘", "反色", "去噪"] {
                t.click(label);
                assert!(
                    view()
                        .controls
                        .iter()
                        .any(|c| c.label.as_str() == label && c.value == 1)
                );
            }
        }
        "crop" => {
            t.combos();
            assert_eq!(
                view()
                    .controls
                    .iter()
                    .find(|c| c.id == "fit")
                    .unwrap()
                    .value,
                0
            );
            t.click("全篇按下列数值裁剪");
            t.click("重置为自动检测");
            let before = view().hint;
            draw();
            assert_ne!(view().hint, before);
            t.click("查看成品");
            assert!(!view().overlay);
            t.click("调整边界");
            assert!(view().overlay);
            let vector = t.path("矢量裁剪.pdf");
            t.file(&vector);
            t.click("另存 PDF");
            assert!(!view().failed, "{}", view().status);
            assert_eq!(page_count(&vector).unwrap(), 3);
            t.click("转图片后裁剪");
        }
        "redact" => {
            t.click("追加到这些页");
            assert!(view().failed);
            draw();
            assert!(view().hint.contains("本页 1 个"), "{}", view().hint);
            draw();
            assert!(view().hint.contains("本页 2 个"));
            t.click("撤销上个");
            assert!(view().hint.contains("本页 1 个"));
            t.click("清空此页");
            assert!(view().hint.contains("本页 0 个"));
            draw();
            t.click("追加到这些页");
            assert!(view().hint.contains("全文共 3 个"), "{}", view().hint);
            t.click("另存 PDF");
            t.click("返回核对");
            assert!(!t.has("已核对，另存"));
            t.click("另存 PDF");
        }
        _ => {}
    }
    let output = t.path(&format!("{key}-output.pdf"));
    t.file(&output);
    t.click(if key == "redact" {
        "已核对，另存"
    } else {
        "另存 PDF"
    });
    assert!(!view().failed, "{}", view().status);
    let doc = Document::open(&output).unwrap();
    assert_eq!(doc.len(), 3);
    if key == "redact" {
        for page in 0..3 {
            assert!(
                doc.page(page)
                    .unwrap()
                    .text()
                    .unwrap()
                    .all()
                    .trim()
                    .is_empty()
            );
            let bitmap = doc.render(page, 100, 100).unwrap();
            assert_eq!(bitmap.get_pixel(50, 50).0, [0, 0, 0]);
        }
    }
}

fn flatten(t: &Harness, other: &Path) {
    t.open("flatten");
    let s = t.ui.global::<crate::FlattenState>();
    assert!(!t.enabled("开始扁平化"));
    t.files(&[&t.pdf]);
    t.click("添加 PDF");
    t.files(&[other]);
    t.click("继续添加");
    assert_eq!(s.get_files().row_count(), 2);
    t.click(&format!("移除：{}", s.get_files().row_data(1).unwrap()));
    assert_eq!(s.get_files().row_count(), 1);
    t.click(&format!("移除：{}", s.get_files().row_data(0).unwrap()));
    assert_eq!(s.get_files().row_count(), 0);
    t.files(&[&t.pdf, other]);
    t.click("添加 PDF");
    t.click("清空");
    assert_eq!(s.get_files().row_count(), 0);
    t.files(&[&t.pdf]);
    t.click("添加 PDF");
    let dir = t.path("两种扁平化");
    fs::create_dir(&dir).unwrap();
    t.file(&dir);
    t.click("选择目录…");
    t.click("恢复默认");
    assert!(s.get_directory().is_empty());
    t.file(&dir);
    t.click("选择目录…");
    t.click("开始扁平化");
    assert!(!s.get_status().failed, "{}", s.get_status().details);
    let stem = t.pdf.file_stem().unwrap().to_string_lossy();
    let normal = dir.join(format!("{stem}_扁平化.pdf"));
    assert_eq!(page_count(&normal).unwrap(), 3);
    t.click("整页图片化");
    assert!(s.get_raster());
    s.set_dpi(96);
    t.spins(1);
    t.click("开始扁平化");
    assert!(!s.get_status().failed, "{}", s.get_status().details);
    let raster = dir.join(format!("{stem}_扁平化 (2).pdf"));
    let doc = Document::open(&raster).unwrap();
    assert_eq!(doc.len(), 3);
    assert!(doc.page(0).unwrap().text().unwrap().all().trim().is_empty());
}
