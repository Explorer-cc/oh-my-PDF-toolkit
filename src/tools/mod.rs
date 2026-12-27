mod blank;
mod bookmark_split;
mod bookmarks;
mod compress;
mod crop;
mod delete;
mod deskew;
mod enhance;
mod export_images;
mod extract;
mod flatten;
mod images_pdf;
mod impose;
mod insert;
mod marks;
mod merge;
mod metadata;
mod numbering;
mod office;
mod outline;
mod page_tools;
mod password;
mod pdf_batch;
mod pictures;
mod redact;
mod reorder;
mod rotate;
mod simulate;
mod split;
mod stamp;
mod text;
mod watermark;
mod width;

use crate::{AppWindow, Glyphs, ToolCard, ToolGroup};
use slint::{ComponentHandle, Image, ModelRc};

fn compare_file_names(a: &std::path::Path, b: &std::path::Path) -> std::cmp::Ordering {
    let a = a.file_name().unwrap_or_default().to_string_lossy();
    let b = b.file_name().unwrap_or_default().to_string_lossy();
    natord::compare_ignore_case(&a, &b)
}

struct Tool {
    key: &'static str,
    title: &'static str,
    keywords: &'static str,
    icon: fn(&Glyphs<'_>) -> Image,
    bind: fn(&AppWindow),
}

struct Group {
    key: &'static str,
    title: &'static str,
    tools: &'static [Tool],
}

macro_rules! tool {
    ($id:ident, $title:literal, $icon:ident, $keywords:literal) => {
        Tool {
            key: stringify!($id),
            title: $title,
            keywords: $keywords,
            icon: |g| g.$icon(),
            bind: $id::bind,
        }
    };
}

#[rustfmt::skip]
const GROUPS: &[Group] = &[
    Group { key: "combine", title: "合并与拆分", tools: &[
        tool!(merge, "合并 PDF", get_merge, "合并文件 拼接 交替合并"),
        tool!(images_pdf, "图片合并为PDF", get_images_pdf, "图片转PDF 照片 JPG PNG"),
        tool!(split, "拆分 PDF", get_split, "分割 分页 拆页"),
        tool!(bookmark_split, "按书签拆分", get_bookmark_split, "按章节拆分 目录"),
        tool!(extract, "提取页面", get_extract, "抽取页面 选页"),
    ] },
    Group { key: "pages", title: "页面管理", tools: &[
        tool!(reorder, "重排页面", get_reorder, "排序 倒序 反转 替换页面"),
        tool!(insert, "插入空白页", get_insert, "补空白页 插页"),
        tool!(delete, "删除页面", get_delete, "删页 移除页面"),
        tool!(blank, "删除空白页", get_blank, "去空白页 自动删空白页"),
    ] },
    Group { key: "layout", title: "版式与尺寸", tools: &[
        tool!(impose, "多页拼版", get_impose, "拼图 排版 合版 多合一"),
        tool!(rotate, "旋转页面", get_rotate, "转向 方向 旋转PDF"),
        tool!(width, "统一页面尺寸", get_width, "统一页宽 统一页高 纸张大小 缩放 A4 A3"),
        tool!(crop, "裁剪白边", get_crop, "裁切 去白边 裁边"),
    ] },
    Group { key: "convert", title: "转换与提取", tools: &[
        tool!(export_images, "PDF 转图片", get_export_images, "PDF转图片 导出图片 JPG PNG"),
        tool!(office, "Office 转 PDF", get_office, "Word PowerPoint DOC DOCX PPT PPTX"),
        tool!(text, "提取文本", get_text, "文字 提取文字 TXT"),
        tool!(pictures, "提取图片", get_pictures, "导出内嵌图片 提取图像"),
    ] },
    Group { key: "scans", title: "扫描件处理", tools: &[
        tool!(deskew, "倾斜校正", get_deskew, "纠偏 纠斜 扶正"),
        tool!(enhance, "扫描件增强", get_enhance, "滤镜 去噪 黑白 灰度 锐化"),
        tool!(simulate, "扫描件模拟", get_simulate, "模拟扫描 仿扫描"),
    ] },
    Group { key: "marks", title: "页码水印与书签", tools: &[
        tool!(numbering, "添加页码", get_numbering, "编号 Bates 编页"),
        tool!(stamp, "添加水印", get_stamp, "文字水印 图片水印 加水印"),
        tool!(watermark, "删除水印", get_watermark, "去水印 移除水印"),
        tool!(bookmarks, "书签管理", get_bookmarks, "目录 书签编辑 删除书签 导入书签"),
    ] },
    Group { key: "document", title: "文档与安全", tools: &[
        tool!(compress, "PDF 压缩", get_compress, "减小文件 瘦身 压缩PDF"),
        tool!(password, "PDF 密码", get_password, "加密 解密 口令 权限 改密 解锁"),
        tool!(redact, "PDF 脱敏", get_redact, "遮挡 涂黑 打码"),
        tool!(metadata, "文档信息", get_metadata, "元数据 文档属性 作者 标题"),
        tool!(outline, "PDF 转曲", get_outline, "转轮廓 文字转曲"),
        tool!(flatten, "PDF 扁平化", get_flatten, "表单 图片化 栅格化"),
    ] },
];

fn normalize(query: &str) -> String {
    query.split_whitespace().collect::<String>().to_lowercase()
}

pub(crate) fn install(window: &AppWindow) {
    let version = env!("CARGO_PKG_VERSION");
    window.set_app_version(version.strip_suffix(".0").unwrap_or(version).into());
    let glyphs = window.global::<Glyphs>();
    let mut groups = Vec::new();
    let mut index = Vec::new();
    for group in GROUPS {
        let mut cards = Vec::new();
        for tool in group.tools {
            let card = ToolCard {
                key: tool.key.into(),
                title: tool.title.into(),
                icon: (tool.icon)(&glyphs),
                group_key: group.key.into(),
            };
            let words = [tool.title, tool.key, tool.keywords]
                .map(normalize)
                .join(" ");
            index.push((words, group.title, card.clone()));
            cards.push(card);
            (tool.bind)(window);
        }
        groups.push(ToolGroup {
            key: group.key.into(),
            title: group.title.into(),
            cards: ModelRc::from(cards.as_slice()),
        });
    }
    let initial = index
        .iter()
        .find(|(_, _, card)| card.key == "merge")
        .expect("合并 PDF 必须登记")
        .2
        .clone();
    window.set_open_group(initial.group_key.clone());
    window.set_active_tool(initial);
    window.set_groups(ModelRc::from(groups.as_slice()));
    window.on_find_tools(move |query| {
        let keyword = normalize(&query);
        if keyword.is_empty() {
            return ModelRc::default();
        }
        let hits: Vec<_> = index
            .iter()
            .filter(|(words, title, _)| words.contains(&keyword) || *title == keyword)
            .map(|(_, _, card)| card.clone())
            .collect();
        ModelRc::from(hits.as_slice())
    });
}

#[cfg(test)]
mod ui_tests;
