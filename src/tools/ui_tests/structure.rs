use super::*;
use crate::pdf::{
    page_ops::page_count,
    structure::{info, outlines},
};
use slint::{ComponentHandle, Model};
use std::{fs, path::Path};

pub(super) fn run(t: &Harness) {
    impose(t);
    let marked = t.path("带书签.pdf");
    bookmarks(t, &marked);
    split(t, &marked);
    metadata(t, &marked);
    compress(t, &marked);
    width(t);
}

fn impose(t: &Harness) {
    t.open("impose");
    let s = t.ui.global::<crate::ImposeState>();
    assert!(!t.enabled("更新预览"));
    assert!(!t.enabled("复制整图"));
    assert!(!t.enabled("保存 PDF"));
    t.cancel();
    t.click("选择 PDF");
    assert!(s.get_source_name().is_empty());
    s.set_rows(2);
    s.set_cols(2);
    s.set_gap(5);
    t.spins(3);
    assert_eq!((s.get_cols(), s.get_rows(), s.get_gap()), (2, 2, 5));
    t.combos();
    assert_eq!(s.get_paper(), 0);
    s.set_rows(1);
    t.file(&t.pdf);
    t.click("选择 PDF");
    assert_eq!(s.get_sheet_count(), 2, "{}", s.get_error());
    assert!(!t.enabled("上一张"));
    t.click("下一张");
    assert_eq!(s.get_current(), 1);
    assert!(!t.enabled("下一张"));
    t.click("复制整图");
    assert!(
        s.get_message().contains("已复制第 2 张"),
        "{}",
        s.get_error()
    );
    t.click("上一张");
    assert_eq!(s.get_current(), 0);
    s.set_pages("99".into());
    t.click("更新预览");
    assert!(!s.get_error().is_empty());
    s.set_pages("3,1,2".into());
    s.set_paper(1);
    t.click("更新预览");
    assert!(s.get_error().is_empty());
    assert!(s.get_bitmap().size().width > 0);
    t.cancel();
    t.click("保存 PDF");
    let output = t.path("拼版.pdf");
    t.file(&output);
    t.click("保存 PDF");
    assert!(s.get_error().is_empty(), "{}", s.get_error());
    assert_eq!(page_count(&output).unwrap(), 2);

    let changing = t.path("拼版源文件.pdf");
    fs::copy(&t.pdf, &changing).unwrap();
    s.set_pages("".into());
    s.set_cols(1);
    s.set_paper(0);
    t.file(&changing);
    t.click("选择 PDF");
    assert_eq!(s.get_sheet_count(), 3);
    crate::pdf::fixture::pdf(&changing, &[(100, 100, "")]);
    let stale = t.path("过期拼版.pdf");
    t.file(&stale);
    t.click("保存 PDF");
    assert!(!stale.exists());
    assert!(s.get_error().contains("重新预览"));
    assert_eq!(s.get_sheet_count(), 0);
    assert_eq!(s.get_bitmap().size().width, 0);
    assert!(!t.enabled("复制整图"));
    t.click("更新预览");
    assert_eq!(s.get_sheet_count(), 1);
    // The page count is unchanged, but the visible content has changed.
    crate::pdf::fixture::pdf(&changing, &[(100, 100, "0 0 100 100 re f")]);
    t.click("复制整图");
    assert!(s.get_error().contains("重新预览"));
    assert_eq!(s.get_sheet_count(), 0);
    assert!(!t.enabled("保存 PDF"));
    t.click("更新预览");
    t.click("复制整图");
    assert!(s.get_message().contains("已复制"));
    t.file(&stale);
    t.click("保存 PDF");
    assert_eq!(page_count(&stale).unwrap(), 1);
}

fn bookmarks(t: &Harness, marked: &Path) {
    t.open("bookmarks");
    let s = t.ui.global::<crate::BookmarksState>();
    assert!(!t.enabled("新增"));
    t.file(&t.pdf);
    t.click("选择 PDF");
    assert_eq!(s.get_pages(), 3, "{}", s.get_message());
    assert_eq!(s.get_total(), 0);
    assert!(!t.enabled("删除分支"));
    assert!(!t.enabled("撤销"));
    s.set_name("序章".into());
    t.click("新增");
    assert_eq!(s.get_total(), 1);
    t.click("定位书签 序章");
    t.click("选择删除 序章");
    t.click("选择删除 序章");
    assert!(!s.get_rows().row_data(0).unwrap().marked);
    t.click("下一页");
    assert_eq!(s.get_page(), 2);
    t.spins(1);
    assert_eq!(s.get_page(), 2);
    assert!(s.get_bitmap().size().width > 0);
    t.click("上一页");
    assert_eq!(s.get_page(), 1);
    s.set_name("第一章".into());
    s.set_color_text("#ab1234".into());
    t.click("应用修改");
    assert_eq!(s.get_name(), "第一章");
    assert_eq!(s.get_color_text(), "#AB1234");
    t.click("撤销");
    assert_eq!(s.get_name(), "序章");
    t.click("重做");
    assert_eq!(s.get_name(), "第一章");
    assert!(!t.enabled("重做"));
    s.set_name("小节".into());
    s.set_page(2);
    t.click("新增");
    assert_eq!(s.get_selected(), 1);
    t.click("上移");
    assert_eq!(s.get_selected(), 0);
    t.click("下移");
    assert_eq!(s.get_selected(), 1);
    t.click("设为子项");
    assert_eq!(s.get_rows().row_data(1).unwrap().depth, 2);
    t.click("提升一级");
    assert_eq!(s.get_rows().row_data(1).unwrap().depth, 1);
    t.drag_in("定位书签 小节", (0.3, 0.5), (0.5, 0.5));
    t.wait();
    assert_eq!(s.get_rows().row_data(1).unwrap().depth, 2);
    t.click("定位书签 小节");
    t.click("选择删除 小节");
    t.click("选择删除 小节");
    t.click("定位书签 第一章");
    assert_eq!(s.get_selected(), 0);
    s.set_name("第二章".into());
    s.set_page(3);
    t.click("新增");
    assert_eq!(s.get_selected(), 2);
    assert!(!t.enabled("下一页"));
    t.click("定位书签 第二章");
    t.click("选择删除 第二章");
    t.click("选择删除 第二章");
    let json = t.path("书签.json");
    t.file(&json);
    t.click("导出 JSON");
    let original = outlines::read_import(&json, 3).unwrap();
    assert_eq!(original.len(), 3);
    assert_eq!(original[0].rgb, [0xab, 0x12, 0x34]);
    assert_eq!(original[1].level, 2);
    assert_eq!(original[2].page, 3);
    t.click("定位书签 第一章");
    s.set_query("第二章".into());
    s.invoke_action("filter".into());
    assert_eq!(s.get_rows().row_count(), 1);
    assert_eq!(s.get_selected(), -1);
    assert!(s.get_name().is_empty() && !t.enabled("删除分支"));
    s.invoke_action("delete".into());
    assert_eq!(s.get_confirm(), 0);
    t.click("选择删除 第二章");
    t.click("删除分支");
    assert!(s.get_delete_prompt().contains("第二章"));
    t.click("确认");
    assert_eq!(s.get_total(), 2);
    assert_eq!(s.get_rows().row_data(0).unwrap().label, "第一章");
    t.click("撤销");
    assert_eq!(s.get_total(), 3);
    t.click("选择删除 第一章");
    assert!(s.get_rows().row_data(0).unwrap().marked);
    t.click("删除分支");
    assert_eq!(s.get_confirm(), 1);
    assert!(s.get_delete_prompt().contains("第一章") && s.get_delete_prompt().contains("共 2 项"));
    t.click("取消");
    assert_eq!(s.get_confirm(), 0);
    assert_eq!(s.get_total(), 3);
    t.click("删除分支");
    t.click("确认");
    assert_eq!(s.get_total(), 1);
    assert_eq!(s.get_name(), "第二章");
    t.click("清空书签");
    assert_eq!(s.get_confirm(), 2);
    t.click("取消");
    assert_eq!(s.get_total(), 1);
    t.click("清空书签");
    t.click("确认");
    assert_eq!(s.get_total(), 0);
    let txt = t.path("书签.txt");
    fs::write(&txt, "前言 1\n  内容 2\n").unwrap();
    t.file(&txt);
    t.click("导入 JSON / TXT");
    assert_eq!(s.get_total(), 2);
    assert_eq!(s.get_rows().row_data(1).unwrap().depth, 2);
    t.click("定位书签 内容");
    assert_eq!(s.get_page(), 2);
    t.click("选择删除 内容");
    t.click("定位书签 前言");
    t.click("选择删除 前言");
    assert!(s.get_rows().iter().all(|r| r.marked));
    let (x, y) = t.center("搜索书签标题");
    t.at(x, y);
    let window = t.ui.window();
    window.dispatch_event(slint::platform::WindowEvent::KeyPressed { text: "前".into() });
    window.dispatch_event(slint::platform::WindowEvent::KeyReleased { text: "前".into() });
    t.wait();
    assert_eq!(s.get_rows().row_count(), 1);
    assert_eq!(s.get_rows().row_data(0).unwrap().label, "前言");
    t.file(&json);
    t.click("导入 JSON / TXT");
    assert_eq!(s.get_total(), 3);
    t.file(marked);
    t.click("另存 PDF");
    assert!(marked.is_file(), "{}", s.get_message());
    let (pages, saved) = outlines::load(marked).unwrap();
    assert_eq!(pages, 3);
    assert_eq!(saved.len(), 3);
    assert_eq!((saved[0].rgb, saved[1].level), ([0xab, 0x12, 0x34], 2));
    let other = t.path("书签副本.pdf");
    fs::copy(marked, &other).unwrap();
    t.files(&[marked, &other]);
    t.click("批量清空…");
    assert_eq!(s.get_confirm(), 3);
    t.click("取消");
    assert_eq!(s.get_confirm(), 0);
    let dir = t.path("清空结果");
    fs::create_dir(&dir).unwrap();
    t.files(&[marked, &other]);
    t.click("批量清空…");
    t.file(&dir);
    t.click("确认");
    assert!(s.get_message().contains("成功 2 份"), "{}", s.get_message());
    for name in ["带书签_无书签.pdf", "书签副本_无书签.pdf"] {
        assert!(outlines::load(&dir.join(name)).unwrap().1.is_empty());
    }
    assert_eq!(outlines::load(marked).unwrap().1.len(), 3);
}

fn split(t: &Harness, marked: &Path) {
    t.open("bookmark_split");
    let s = t.ui.global::<crate::BookmarkSplitState>();
    t.file(&t.pdf);
    t.click("选择 PDF");
    assert!(!t.enabled("全选"));
    assert!(s.get_message().contains("没有书签"));
    t.file(marked);
    t.click("选择 PDF");
    assert_eq!(s.get_rows().row_count(), 3);
    assert!(!t.enabled("选择目录并拆分"));
    t.click("按层级勾选");
    assert_eq!(s.get_count(), 2);
    t.click("全选");
    assert_eq!(s.get_count(), 3);
    t.click("清空");
    assert_eq!(s.get_count(), 0);
    t.click("勾选章节 第一章");
    t.click("勾选章节 第二章");
    assert_eq!(s.get_count(), 2);
    t.click("清空");
    t.click("勾选章节 小节");
    assert_eq!(s.get_count(), 1);
    t.click("文件名前加序号");
    t.click("文件名包含上级标题");
    assert!(!s.get_numbered() && !s.get_hierarchy());
    let dir = t.path("按书签拆分");
    fs::create_dir(&dir).unwrap();
    t.file(&dir);
    t.click("选择目录并拆分");
    assert_eq!(page_count(&dir.join("小节.pdf")).unwrap(), 1);
    t.click("文件名前加序号");
    t.click("文件名包含上级标题");
    s.set_depth(2);
    t.spins(1);
    assert_eq!(s.get_depth(), 2);
    t.click("按层级勾选");
    assert_eq!(s.get_count(), 3);
    t.file(&dir);
    t.click("选择目录并拆分");
    assert!(s.get_message().contains("成功 3 份"), "{}", s.get_message());
    for (name, pages) in [
        ("01 第一章.pdf", 2),
        ("02 第一章 - 小节.pdf", 1),
        ("03 第二章.pdf", 1),
    ] {
        assert_eq!(page_count(&dir.join(name)).unwrap(), pages);
    }
}

fn metadata(t: &Harness, marked: &Path) {
    t.open("metadata");
    let s = t.ui.global::<crate::MetadataState>();
    assert!(!t.enabled("另存新文件"));
    t.files(&[marked]);
    t.click("选择 PDF（可多选）");
    assert!(s.get_writable());
    assert!(s.get_details().contains("3 页"));
    let labels = ["标题", "作者", "主题", "关键词"];
    for label in labels {
        t.click(label);
    }
    assert!(
        s.get_modify_title()
            && s.get_modify_author()
            && s.get_modify_subject()
            && s.get_modify_keywords()
    );
    s.set_doc_title("文集".into());
    s.set_author("甲".into());
    s.set_subject("测试".into());
    s.set_keywords("书签".into());
    let edited = t.path("带文档信息.pdf");
    t.file(&edited);
    t.click("另存新文件");
    assert!(edited.is_file(), "{}", s.get_message());
    assert_eq!(
        info::inspect(&edited).unwrap().values,
        ["文集", "甲", "测试", "书签"]
    );
    t.files(&[&edited]);
    t.click("选择 PDF（可多选）");
    assert!(!t.enabled("另存新文件"));
    for i in 0..4 {
        t.nth("清空", i);
        let values = [
            s.get_doc_title(),
            s.get_author(),
            s.get_subject(),
            s.get_keywords(),
        ];
        assert!(values[i].is_empty());
        assert_eq!(values.iter().filter(|v| v.is_empty()).count(), i + 1);
    }
    t.files(&[&edited, marked]);
    t.click("选择 PDF（可多选）");
    t.click("清空全部文档信息和文档级 XMP 元数据");
    assert!(s.get_clear());
    assert!(!t.enabled("清空"));
    let dir = t.path("批量文档信息");
    fs::create_dir(&dir).unwrap();
    t.file(&dir);
    t.click("另存新文件");
    assert!(s.get_message().contains("成功 2 份"), "{}", s.get_message());
    assert_eq!(
        info::inspect(&dir.join("带文档信息_文档信息.pdf"))
            .unwrap()
            .values,
        ["", "", "", ""]
    );
    assert_eq!(info::inspect(&edited).unwrap().values[0], "文集");
}

fn compress(t: &Harness, marked: &Path) {
    t.open("compress");
    let s = t.ui.global::<crate::CompressState>();
    assert!(!t.enabled("压缩预览"));
    t.files(&[marked]);
    t.click("选择 PDF（可多选）");
    assert_eq!(s.get_mode(), 1);
    t.combos();
    assert_eq!((s.get_mode(), s.get_level()), (1, 1));
    s.set_mode(2);
    t.spins(1);
    assert_eq!(s.get_dpi(), 150);
    s.set_mode(1);
    s.set_target("-1".into());
    t.click("压缩预览");
    assert!(s.get_message().contains("正数"));
    s.set_target("".into());
    t.click("压缩预览");
    assert_eq!(s.get_pages(), 3, "{}", s.get_message());
    t.spins(1);
    assert_eq!((s.get_page(), s.get_pages()), (1, 3));
    assert!(s.get_summary().contains('%'));
    assert!(s.get_before().size().width > 0 && s.get_after().size().width > 0);
    for mode in [1, 0, 2] {
        s.set_mode(mode);
        s.set_level(mode);
        s.set_dpi(96);
        s.set_target(if mode == 0 { "0.000001" } else { "" }.into());
        let output = t.path(&format!("压缩-{mode}.pdf"));
        t.file(&output);
        t.click("压缩并另存");
        assert!(output.is_file(), "{}", s.get_message());
        let (pages, entries) = outlines::load(&output).unwrap();
        assert_eq!((pages, entries.len()), (3, 3));
        assert_eq!(entries[0].rgb, [0xab, 0x12, 0x34]);
        match mode {
            0 => assert!(s.get_message().contains("未达到目标")),
            2 => assert!(s.get_message().contains("96 DPI")),
            _ => assert!(s.get_message().contains('%')),
        }
    }
    s.set_mode(1);
    t.files(&[&t.pdf, marked]);
    t.click("选择 PDF（可多选）");
    assert_eq!(s.get_pages(), 0);
    let dir = t.path("批量压缩");
    fs::create_dir(&dir).unwrap();
    t.file(&dir);
    t.click("压缩并另存");
    assert!(s.get_message().contains("成功 2 份"), "{}", s.get_message());
    assert_eq!(page_count(&dir.join("带书签_压缩.pdf")).unwrap(), 3);

    let large = t.path("不同尺寸.pdf");
    crate::pdf::fixture::pdf(&large, &[(100, 100, ""), (595, 842, "")]);
    t.file(&large);
    t.click("选择 PDF（可多选）");
    assert_eq!(s.get_dpi_limit(), -1);
    s.set_mode(2);
    s.invoke_reset();
    t.wait();
    assert_eq!(s.get_dpi_limit(), 875);
    s.set_dpi(1200);
    assert!(!t.enabled("压缩预览") && !t.enabled("压缩并另存"));
    s.set_dpi(875);
    assert!(t.enabled("压缩预览") && t.enabled("压缩并另存"));
    s.set_dpi(1200);
    s.set_mode(1);
    assert!(t.enabled("压缩预览") && t.enabled("压缩并另存"));
}

fn width(t: &Harness) {
    t.open("width");
    let s = t.ui.global::<crate::WidthState>();
    assert!(!t.enabled("统一并保存"));
    t.cancel();
    t.click("选择文件");
    t.file(&t.pdf);
    t.click("选择文件");
    assert!(s.get_details().contains("3 页"), "{}", s.get_message());
    s.set_millimeters("120".into());
    s.set_height_mm("180".into());
    for mode in 0..=6 {
        s.set_mode(mode);
        s.set_orientation((mode - 4).max(0));
        if mode == 4 {
            t.combos();
            assert_eq!((s.get_mode(), s.get_orientation()), (4, 0));
        }
        let output = t.path(&format!("统一-{mode}.pdf"));
        t.file(&output);
        t.click("选择位置");
        if mode == 2 {
            s.set_millimeters("0".into());
            t.wait();
            assert!(!t.enabled("统一并保存"));
            s.set_millimeters("120".into());
            t.wait();
        }
        t.click("统一并保存");
        assert!(!s.get_failed(), "mode {mode} {}", s.get_message());
        let sizes = crate::pdf::width::inspect(&output).unwrap();
        assert_eq!(sizes.len(), 3);
        let mm = sizes.widest * 25.4 / 72.;
        let expected = [
            100. * 25.4 / 72.,
            100. * 25.4 / 72.,
            120.,
            180.,
            210.,
            297.,
            180.,
        ];
        assert!(
            (mm - expected[mode as usize]).abs() < 0.01,
            "mode {mode}: {mm}"
        );
    }
}
