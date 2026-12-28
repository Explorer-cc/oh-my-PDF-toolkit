use super::*;
use crate::pdf::{page_ops::page_count, render::Document};
use slint::{ComponentHandle, Model};
use std::{fs, path::Path};

pub(super) fn run(t: &Harness) {
    // Nine pages force each eight-up editor to navigate and back, including the
    // last partially filled sheet. Inputs and outputs stay in the test directory.
    let long = t.path("nine-pages.pdf");
    crate::pdf::merge(
        &[crate::pdf::MergeInput {
            path: t.pdf.clone(),
            pages: "1-3,1-3,1-3".into(),
        }],
        &long,
    )
    .unwrap();
    about(t);
    merge(t);
    images(t);
    split(t);
    extract(t);
    reorder(t);
    insert(t, &long);
    delete(t, &long);
    rotate(t, &long);
}

fn about(t: &Harness) {
    use platform::WindowEvent;
    let window = t.ui.window();
    let size = window.size();
    let set_scale = |scale_factor| {
        window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
        window.dispatch_event(WindowEvent::Resized {
            size: size.to_logical(scale_factor),
        });
        t.render(false);
    };
    set_scale(1.5);
    t.press("关于", 0, true);
    assert!(t.has("关闭"));
    t.render(std::env::var_os("TOOLKIT_TEST_SCREENS").is_some());
    // The blank area just inside the header is part of the dialog.
    let (x, y) = t.center("关闭");
    t.at(x - 60., y);
    assert!(t.has("关闭"));
    t.click("关闭");
    assert!(!t.has("关闭"));
    assert_eq!(t.ui.get_active_tool().key, "merge");
    set_scale(1.0);
    t.ui.set_tool_query("解密".into());
    t.press("关于", 0, true);
    t.at(18., 18.);
    assert!(!t.has("关闭"));
    t.press("关于", 0, true);
    window.dispatch_event(WindowEvent::KeyPressed {
        text: platform::Key::Escape.into(),
    });
    window.dispatch_event(WindowEvent::KeyReleased {
        text: platform::Key::Escape.into(),
    });
    assert!(!t.has("关闭"));
    assert_eq!(t.ui.get_tool_query(), "解密");
    t.ui.set_tool_query("".into());
}

fn drag(t: &Harness, from: &str, to: &str) {
    let (x1, y1) = t.center(from);
    let (x2, y2) = t.center(to);
    t.drag(x1, y1, x2, y2);
    t.wait();
}

fn save(t: &Harness, name: &str, count: usize) {
    let out = t.path(name);
    t.file(&out);
    t.click("另存 PDF");
    assert_eq!(
        page_count(&out).unwrap_or_else(|e| panic!("{name}：{e}")),
        count
    );
}

fn inspect_thumbnails(t: &Harness) {
    for i in 1..=8 {
        t.click(&format!("选择第 {i} 页"));
        t.click(&format!("放大第 {i} 页"));
        t.click("关闭预览");
    }
    t.click("下一组");
    t.click("选择第 9 页");
    t.click("放大第 9 页");
    t.click("关闭预览");
    t.click("取消选择");
    t.click("上一组");
    assert!(t.has("选择第 1 页"));
}

fn merge(t: &Harness) {
    t.open("merge");
    let s = t.ui.global::<crate::MergeState>();
    assert!(!t.enabled("开始合并"));
    t.cancel();
    t.click("添加文件");
    assert_eq!(s.get_files().row_count(), 0);
    let p10 = t.path("photo10.pdf");
    let p2 = t.path("photo2.pdf");
    fs::copy(&t.pdf, &p10).unwrap();
    fs::copy(&t.pdf, &p2).unwrap();
    t.files(&[&p10, &p2]);
    t.click("添加文件");
    let first = || s.get_files().row_data(0).unwrap();
    assert_eq!(first().name, "photo10.pdf");
    t.click("按自然序排序");
    assert_eq!(first().name, "photo2.pdf");
    t.click("逆序");
    assert_eq!(first().name, "photo10.pdf");
    t.nth("下移", 0);
    assert_eq!(first().name, "photo2.pdf");
    t.nth("上移", 1);
    assert_eq!(first().name, "photo10.pdf");
    drag(t, "第 1 份文件拖动排序", "第 2 份文件拖动排序");
    assert_eq!(first().name, "photo2.pdf");
    t.nth("移除", 1);
    assert_eq!(s.get_files().row_count(), 1);
    t.click("倒序");
    assert!(first().reversed);
    t.click("✓ 倒序");
    assert!(!first().reversed);
    t.click("倒序");
    t.files(&[&t.image]);
    t.click("继续添加");
    assert!(s.get_files().row_data(1).unwrap().picture);
    t.click("交替合并");
    assert!(s.get_collate());
    let out = t.path("clicked-merge.pdf");
    t.file(&out);
    t.click("选择位置");
    t.click("开始合并");
    assert!(s.get_saved(), "{}", s.get_error());
    let mixed = Document::open(&out).unwrap();
    let original = Document::open(&t.pdf).unwrap();
    assert_eq!(mixed.len(), 4);
    assert_eq!(
        mixed.render(0, 180, 200).unwrap(),
        original.render(2, 180, 200).unwrap()
    );
    assert!((mixed.size(1).unwrap().0 - 595.2756).abs() < 0.02);
    t.click("交替合并");
    assert!(!s.get_collate() && !s.get_saved());
    t.nth("移除", 1);
    let previous = fs::read(&out).unwrap();
    s.invoke_edit_pages(0, "1".into());
    for n in [2, 3] {
        t.click("开始合并");
        let next = t.path(&format!("clicked-merge ({n}).pdf"));
        assert!(s.get_saved(), "{}", s.get_error());
        assert_eq!(s.get_saved_path(), next.to_string_lossy().as_ref());
        assert_eq!(page_count(&next).unwrap(), 1);
        assert_eq!(fs::read(&out).unwrap(), previous);
    }
    t.file(&p2);
    t.click("选择位置");
    t.click("开始合并");
    assert!(!s.get_saved() && s.get_error().contains("输入文件"));
    t.nth("移除", 0);
    assert!(t.has("添加文件"));
}

fn images(t: &Harness) {
    t.open("images_pdf");
    let s = t.ui.global::<crate::ImagesPdfState>();
    let imgs: Vec<_> = (1..=9)
        .rev()
        .map(|i| {
            let path = t.path(&format!("picture{i}.png"));
            fs::copy(&t.image, &path).unwrap();
            path
        })
        .collect();
    let refs: Vec<_> = imgs.iter().map(|p| p.as_path()).collect();
    t.files(&refs[..2]);
    t.click("添加图片");
    t.files(&refs[2..]);
    t.click("继续添加");
    assert_eq!(s.get_total(), 9, "{}", s.get_message());
    inspect_thumbnails(t);
    let first = || s.get_tiles().row_data(0).unwrap().caption;
    t.click("自然排序");
    assert!(first().contains("picture1.png"));
    t.click("逆序");
    assert!(first().contains("picture9.png"));
    drag(t, "选择第 1 页", "选择第 2 页");
    assert!(first().contains("picture8.png"));
    t.click("选择第 1 页");
    t.click("选择第 2 页");
    assert_eq!(s.get_marked(), 2);
    s.set_jump("3".into());
    t.click("移动");
    assert!(s.get_tiles().row_data(2).unwrap().marked);
    t.click("旋转选中 90°");
    assert!(s.get_tiles().row_data(2).unwrap().caption.contains("90°"));
    t.click("取消选择");
    assert_eq!(s.get_marked(), 0);
    t.click("选择第 1 页");
    t.click("移除选中");
    assert_eq!(s.get_total(), 8);
    t.spins(1);
    assert_eq!(s.get_dpi(), 96);
    s.set_paper(1);
    s.set_dpi(1200);
    assert_eq!(s.get_dpi_limit(), 813);
    assert!(!t.enabled("另存 PDF") && !t.enabled("更新预览"));
    s.invoke_act("refresh".into(), 0, 0);
    assert!(s.get_failed() && s.get_message().contains("813 DPI"));
    s.set_dpi(813);
    t.click("更新预览");
    assert!(!s.get_failed() && t.enabled("另存 PDF"));
    s.set_paper(2);
    assert_eq!(s.get_dpi_limit(), 575);
    assert!(!t.enabled("另存 PDF"));
    s.set_dpi(48);
    for paper in [1, 2, 3] {
        s.set_paper(paper);
        s.set_fit(paper - 1);
        s.set_side(1);
        s.set_mm_width("90".into());
        s.set_mm_height("130".into());
        t.wait();
        if paper == 3 {
            t.combos();
            assert_eq!((s.get_paper(), s.get_side(), s.get_fit()), (3, 1, 2));
        }
        t.click("更新预览");
        assert!(!s.get_failed(), "{}", s.get_message());
    }
    t.click("居中");
    assert!(!s.get_center());
    s.set_top("1000".into());
    t.click("更新预览");
    assert!(s.get_failed());
    s.set_top("5".into());
    t.click("更新预览");
    assert!(s.get_ready());
    save(t, "clicked-pictures.pdf", 8);
    let (w, h) = Document::open(&t.path("clicked-pictures.pdf"))
        .unwrap()
        .size(0)
        .unwrap();
    assert!((w - 130. * 72. / 25.4).abs() < 0.02 && (h - 90. * 72. / 25.4).abs() < 0.02);
    t.click("清空");
    assert_eq!(s.get_total(), 0);
}

fn split(t: &Harness) {
    t.open("split");
    let s = t.ui.global::<crate::SplitState>();
    t.file(&t.pdf);
    t.click("选择文件");
    assert!(s.get_count_label().contains('3'));
    t.combos();
    assert_eq!(s.get_method(), 0);
    for (method, selector, counts) in [
        (0, "1,2-3", vec![1, 2]),
        (1, "2", vec![2, 1]),
        (2, "", vec![1, 1, 1]),
        (3, "", vec![2, 1]),
        (4, "1,3\n2", vec![2, 1]),
    ] {
        s.set_method(method);
        s.set_selector(selector.into());
        t.wait();
        let folder = t.path(&format!("split-mode-{method}"));
        fs::create_dir(&folder).unwrap();
        t.file(&folder);
        t.click("选择目录");
        t.click("开始拆分");
        assert!(!s.get_failed(), "{}", s.get_message());
        let mut outputs: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        outputs.sort();
        assert_eq!(
            outputs
                .iter()
                .map(|p| page_count(p).unwrap())
                .collect::<Vec<_>>(),
            counts
        );
    }
    t.click("开始拆分");
    assert!(s.get_failed() && s.get_message().contains("已存在"));
}

fn extract(t: &Harness) {
    t.open("extract");
    let s = t.ui.global::<crate::ExtractState>();
    t.file(&t.pdf);
    t.click("选择文件");
    assert_eq!(s.get_page_count(), 3);
    let out = t.path("clicked-extract.pdf");
    t.file(&out);
    t.click("选择位置");
    t.click("偶数页");
    assert_eq!(s.get_selector(), "2n");
    t.click("奇数页");
    assert_eq!(s.get_selector(), "2n+1");
    t.click("提取并保存");
    assert_eq!(page_count(&out).unwrap(), 2);
    s.set_selector("!1-3".into());
    t.wait();
    assert!(!t.enabled("提取并保存"));
}

fn reorder(t: &Harness) {
    t.open("reorder");
    let s = t.ui.global::<crate::ReorderState>();
    t.files(&[&t.pdf]);
    t.click("添加 PDF");
    assert_eq!(s.get_total(), 3);
    t.click("一键倒序");
    assert_eq!(s.get_selector(), "3,2,1");
    save(t, "clicked-reverse.pdf", 3);
    s.set_mode(1);
    t.wait();
    t.files(&[&t.pdf, &t.pdf]);
    t.click("继续添加");
    assert_eq!(s.get_total(), 9, "{}", s.get_message());
    inspect_thumbnails(t);
    drag(t, "选择第 1 页", "选择第 2 页");
    assert_eq!(s.get_selector(), "2-3,1,4-9");
    t.click("选择第 1 页");
    s.set_jump("3".into());
    t.click("移动");
    assert!(s.get_tiles().row_data(2).unwrap().marked);
    t.click("取消选择");
    assert!(!t.enabled("替换选中页"));
    t.click("选择第 1 页");
    s.set_replacement(2);
    t.combos();
    t.spins(1);
    assert_eq!((s.get_mode(), s.get_replacement()), (1, 2));
    t.file(&t.pdf);
    t.click("替换选中页");
    assert_eq!(s.get_marked(), 0);
    assert!(s.get_tiles().row_data(0).unwrap().caption.contains("原2"));
    t.click("选择第 2 页");
    t.file(&t.image);
    t.click("替换选中页");
    assert_eq!(s.get_marked(), 0);
    save(t, "clicked-reorder.pdf", 9);
    t.click("清空");
    assert_eq!(s.get_total(), 0);
}

fn choose(t: &Harness, long: &Path) {
    t.file(&t.pdf);
    t.click("选择 PDF");
    t.file(long);
    t.click("更换 PDF");
    inspect_thumbnails(t);
}

fn insert(t: &Harness, long: &Path) {
    t.open("insert");
    let s = t.ui.global::<crate::InsertState>();
    choose(t, long);
    s.set_mode(0);
    t.click("预览插页");
    assert_eq!(s.get_total(), 10);
    t.click("重选");
    assert_eq!(s.get_total(), 9);
    s.set_mode(1);
    s.set_selector("1,3-4".into());
    s.set_side(1);
    s.set_paper(1);
    t.wait();
    t.combos();
    assert_eq!((s.get_mode(), s.get_side(), s.get_paper()), (1, 1, 1));
    t.click("预览插页");
    assert_eq!(s.get_total(), 12);
    assert!(s.get_tiles().row_data(0).unwrap().blank);
    t.click("重选");
    s.set_mode(2);
    s.set_selector("3".into());
    s.set_paper(2);
    t.click("预览插页");
    assert_eq!(s.get_total(), 12);
    t.click("重选");
    t.click("选择第 1 页");
    assert_eq!(s.get_mode(), 3);
    t.click("取消选择");
    t.click("选择第 2 页");
    s.set_paper(3);
    s.set_mm_width("125".into());
    s.set_mm_height("195".into());
    t.click("预览插页");
    assert!(s.get_ready() && s.get_tiles().row_data(1).unwrap().blank);
    save(t, "clicked-insert.pdf", 10);
    let (w, h) = Document::open(&t.path("clicked-insert.pdf"))
        .unwrap()
        .size(1)
        .unwrap();
    assert!((w - 125. * 72. / 25.4).abs() < 0.02 && (h - 195. * 72. / 25.4).abs() < 0.02);
}

fn delete(t: &Harness, long: &Path) {
    t.open("delete");
    let s = t.ui.global::<crate::DeleteState>();
    choose(t, long);
    t.click("全选");
    assert_eq!(s.get_marked(), 9);
    assert!(!t.enabled("另存 PDF"));
    t.click("反选");
    assert_eq!(s.get_marked(), 0);
    t.click("选择第 2 页");
    t.click("取消选择");
    s.set_selector("2,7-9".into());
    t.click("按页码勾选");
    assert_eq!(s.get_marked(), 4);
    save(t, "clicked-delete.pdf", 5);
}

fn rotate(t: &Harness, long: &Path) {
    t.open("rotate");
    let s = t.ui.global::<crate::RotateState>();
    choose(t, long);
    s.set_mode(0);
    let tile = |i| s.get_tiles().row_data(i).unwrap().caption;
    t.click("旋转");
    assert!(tile(0).contains("90°"));
    t.click("选择第 1 页");
    assert_eq!(s.get_mode(), 4);
    t.click("旋转");
    assert!(tile(0).contains("180°"));
    t.click("恢复选中");
    assert!(!tile(0).contains("旋转") && tile(1).contains("90°"));
    t.click("取消选择");
    t.click("全部恢复");
    assert!(!tile(1).contains("旋转"));
    s.set_mode(2);
    s.set_angle(1);
    t.click("旋转");
    assert!(tile(0).contains("180°") && !tile(1).contains("旋转"));
    s.set_mode(3);
    s.set_angle(2);
    t.click("旋转");
    assert!(tile(1).contains("270°"));
    s.set_mode(1);
    s.set_selector("1,3".into());
    s.set_angle(0);
    t.wait();
    t.combos();
    assert_eq!((s.get_mode(), s.get_angle()), (1, 0));
    t.click("旋转");
    assert!(tile(0).contains("270°"));
    save(t, "clicked-rotate.pdf", 9);
}
