use super::*;
pub(super) fn text(t: &Harness) {
    t.open("text");
    t.combos();
    t.file(&t.pdf);
    t.click("选择 PDF");
    t.click("保留原有换行");
    t.click("提取文本");
    assert!(t.ui.global::<crate::TextState>().get_result().contains("A"));
    t.click("复制全文");
    assert!(
        t.ui.global::<crate::TextState>()
            .get_message()
            .contains("已复制")
    );
    let txt = t.path("文本.txt");
    t.file(&txt);
    t.click("保存 TXT");
    assert!(std::fs::read_to_string(txt).unwrap().contains("C"));
}

use crate::pdf::{fixture, page_ops::page_count};
use std::fs;
pub(super) fn pictures(t: &Harness) {
    let input = t.path("内嵌图片.pdf");
    crate::pdf::raster_pdf::write_pages(&input, 10, |i| {
        Ok((
            image::RgbImage::from_pixel(30, 40, image::Rgb([32, i as u8, 18])),
            60.,
            80.,
        ))
    })
    .unwrap();
    t.open("pictures");
    t.spins(2);
    let s = t.ui.global::<crate::PicturesState>();
    t.file(&input);
    t.click("选择 PDF");
    t.click("去重");
    t.click("扫描图片");
    assert_eq!(s.get_count(), 10, "{}", s.get_message());
    t.click("清空选择");
    assert!(!t.enabled("导出所选"));
    for i in 0..10 {
        if i == 8 {
            t.click("下一组");
            assert_eq!(s.get_offset(), 8);
        }
        t.click(&format!("选择图片 {}", i + 1));
        assert_eq!(s.get_selected(), (i + 1) as i32);
        let out = t.path(&format!("单图-{i}.png"));
        t.file(&out);
        t.nth("另存", i % 8);
        assert_eq!(image::image_dimensions(out).unwrap(), (30, 40));
    }
    t.click("上一组");
    t.click("清空选择");
    t.click("全选");
    let dir = t.path("图片集");
    fs::create_dir(&dir).unwrap();
    t.file(&dir);
    t.click("导出所选");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 10);
}

pub(super) fn password(t: &Harness) {
    t.open("password");
    t.combos();
    let s = t.ui.global::<crate::PasswordState>();
    t.file(&t.pdf);
    t.click("选择文件");
    let out = t.path("加密.pdf");
    s.set_new_password("temporary-A7".into());
    s.set_confirmation("different".into());
    assert!(!t.enabled("添加密码并另存…"));
    s.set_confirmation("temporary-A7".into());
    for name in ["禁止打印", "禁止复制", "禁止编辑", "禁止批注"] {
        t.click(name);
    }
    assert!(s.get_no_print() && s.get_no_copy() && s.get_no_edit() && s.get_no_annotate());
    t.file(&out);
    t.click("添加密码并另存…");
    assert!(out.exists(), "{}", s.get_message());
    assert!(s.get_new_password().is_empty());
    s.set_mode(2);
    t.file(&out);
    t.click("选择文件");
    s.set_known("temporary-A7".into());
    t.click("检查权限");
    assert!(!s.get_failed(), "{}", s.get_message());
    s.set_new_password("temporary-B8".into());
    s.set_confirmation("temporary-B8".into());
    let changed = t.path("已修改.pdf");
    t.file(&changed);
    t.click("修改密码并另存…");
    assert!(changed.exists(), "{}", s.get_message());
    s.set_mode(1);
    t.file(&changed);
    t.click("选择文件");
    s.set_known("mistyped".into());
    let rejected = t.path("密码错误.pdf");
    t.file(&rejected);
    t.click("移除密码并另存…");
    assert!(s.get_failed() && !rejected.exists());
    s.set_known("temporary-B8".into());
    let clear = t.path("移除密码.pdf");
    t.file(&clear);
    t.click("移除密码并另存…");
    assert_eq!(page_count(&clear).unwrap(), 3);
}

pub(super) fn outline(t: &Harness) {
    t.open("outline");
    let s = t.ui.global::<crate::OutlineState>();
    let other = t.path("副本.pdf");
    fs::copy(&t.pdf, &other).unwrap();
    t.file(&t.pdf);
    t.click("添加 PDF");
    t.file(&other);
    t.click("继续添加");
    assert_eq!(s.get_files().row_count(), 2);
    for i in [1, 0] {
        let name = s.get_files().row_data(i).unwrap();
        t.click(&format!("移除：{name}"));
        assert_eq!(s.get_files().row_count(), i);
    }
    t.file(&t.pdf);
    t.click("添加 PDF");
    t.click("清空");
    assert!(!t.enabled("开始转曲"));
    t.file(&t.pdf);
    t.click("添加 PDF");
    let dir = t.path("转曲");
    fs::create_dir(&dir).unwrap();
    t.file(&dir);
    t.click("选择目录…");
    t.click("恢复默认");
    assert!(s.get_directory().is_empty());
    t.file(&dir);
    t.click("选择目录…");
    t.click("开始转曲");
    assert_eq!(page_count(&dir.join("样本_转曲.pdf")).unwrap(), 3);
}

pub(super) fn watermark(t: &Harness) {
    let pdf = t.path("含水印.pdf");
    fixture::pdf(
        &pdf,
        &[(
            400,
            400,
            "/Artifact << /Subtype /Watermark >> BDC BT /F1 54 Tf 60 200 Td (DRAFT) Tj ET EMC",
        ); 2],
    );
    t.open("watermark");
    t.combos();
    let s = t.ui.global::<crate::WatermarkState>();
    s.set_minimum_index(0);
    t.file(&pdf);
    t.click("选择文件");
    t.click("扫描水印");
    t.click("重新扫描");
    assert!(s.get_rows().row_count() > 0, "{}", s.get_message());
    let first = s.get_rows().row_data(0).unwrap();
    t.click(&format!("查看第 {} 页", first.first));
    t.click(&format!("删除整组：{}", first.title));
    if t.enabled("清空") {
        t.click("清空");
    }
    t.click("全选");
    t.click("清空");
    assert!(!t.enabled("删除后"));
    t.click("只选 5 分及以上");
    if t.enabled("全选") {
        t.click("全选");
    }
    t.click("下一页");
    t.click("上一页");
    t.click("删除后");
    assert!(s.get_after(), "{}", s.get_message());
    t.click("原件");
    assert!(!s.get_after());
    t.click("删除后");
    let output = t.path("已清除.pdf");
    t.file(&output);
    t.click("另存为 PDF");
    assert_eq!(page_count(&output).unwrap(), 2);
    assert!(
        !crate::pdf::render::Document::open(&output)
            .unwrap()
            .page(0)
            .unwrap()
            .text()
            .unwrap()
            .all()
            .contains("DRAFT")
    );
}

pub(super) fn numbering(t: &Harness) {
    let a = t.path("A.pdf");
    let b = t.path("B.pdf");
    fixture::pdf(&a, &[(320, 400, ""); 3]);
    fs::copy(&a, &b).unwrap();
    t.open("numbering");
    t.spins(4);
    t.combos();
    let s = t.ui.global::<crate::NumberingState>();
    t.file(&a);
    t.click("选择 PDF（可多选）");
    assert!(s.get_view().ready, "{}", s.get_view().status);
    t.click("下一页");
    assert_eq!(s.get_view().page, 2);
    t.click("上一页");
    t.click("加粗");
    t.click("偶数页左右镜像");
    assert!(s.get_options().bold && s.get_options().mirror);
    for (i, name) in [
        "左上", "上中", "右上", "左中", "居中", "右中", "左下", "下中", "右下",
    ]
    .iter()
    .enumerate()
    {
        t.click(name);
        assert_eq!(s.get_options().anchor, i as i32);
    }
    let out = t.path("页码.pdf");
    t.file(&out);
    t.click("另存 PDF");
    assert_eq!(page_count(&out).unwrap(), 3);
    let mut o = s.get_options();
    o.kind = 6;
    s.set_options(o);
    t.spins(6);
    t.files(&[&a, &b]);
    t.click("选择 PDF（可多选）");
    t.click("›");
    assert_eq!(s.get_view().file, 2);
    t.click("‹");
    t.click("后移");
    assert_eq!(s.get_view().file, 2);
    t.click("前移");
    let dir = t.path("连续");
    fs::create_dir(&dir).unwrap();
    t.file(&dir);
    t.click("批量另存");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
}

pub(super) fn stamp(t: &Harness) {
    t.open("stamp");
    t.combos();
    let s = t.ui.global::<crate::StampState>();
    let mut o = s.get_options();
    o.content = "TEST".into();
    o.points = 13;
    s.set_options(o);
    t.file(&t.pdf);
    t.click("选择 PDF");
    assert!(s.get_view().ready, "{}", s.get_view().status);
    t.click("下一页");
    t.click("上一页");
    for name in ["加粗", "放在正文下方", "平铺水印"] {
        t.click(name);
    }
    assert!(s.get_options().bold && s.get_options().below && s.get_options().tile);
    t.drag_in("水印定位预览", (0.5, 0.5), (0.3, 0.4));
    assert!((s.get_options().center_x - 0.3).abs() < 0.02);
    t.spins(4);
    t.click("恢复居中");
    assert_eq!(s.get_options().center_x, 0.5);
    let text = t.path("文字水印.pdf");
    t.file(&text);
    t.click("另存 PDF");
    assert!(text.exists());
    let mut o = s.get_options();
    o.picture = true;
    s.set_options(o);
    t.file(&t.image);
    t.click("选择 PNG 或 JPEG");
    t.spins(4);
    t.cancel();
    t.click("更换图片");
    let pic = t.path("图片水印.pdf");
    t.file(&pic);
    t.click("另存 PDF");
    assert_eq!(page_count(&pic).unwrap(), 3);
}

pub(super) fn office(t: &Harness) {
    t.open("office");
    let s = t.ui.global::<crate::OfficeState>();
    s.set_word(false);
    s.set_powerpoint(false);
    t.click("重新检测");
    let has_word = s.get_word();
    if !s.get_unlocked() {
        s.set_word(true);
    }
    t.click("重新检测");
    if !s.get_word() {
        s.set_word(true);
    }
    let doc = t.path("受保护.docx");
    fs::write(&doc, [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]).unwrap();
    t.file(&doc);
    t.click("选择文件…");
    t.cancel();
    t.click("重新选择…");
    let dir = t.path("Office");
    fs::create_dir(&dir).unwrap();
    t.file(&dir);
    t.click("选择目录…");
    t.click("导出 PDF");
    assert!(
        s.get_failed() && s.get_details().contains("密码"),
        "{}",
        s.get_details()
    );
    if has_word && cfg!(windows) {
        let sample = t.path("本地文档.doc");
        fs::write(&sample, br"{\rtf1\ansi Test of local PDF conversion.\par}").unwrap();
        t.file(&sample);
        t.click("重新选择…");
        t.click("导出 PDF");
        assert!(!s.get_failed(), "{}", s.get_details());
        assert_eq!(page_count(&dir.join("本地文档.pdf")).unwrap(), 1);
    }
}
