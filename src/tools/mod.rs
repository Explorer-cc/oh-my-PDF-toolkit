mod merge;
mod split;
mod extract;
mod reorder;
mod page_tools;
mod impose;
mod blank;
mod images_pdf;
mod export_images;
mod password;
mod office;
mod width;
mod pdf_batch;
mod outline;
mod flatten;

use crate::{AppWindow, Glyphs, ToolCard};
use slint::{ComponentHandle, Image, ModelRc, VecModel};
use std::rc::Rc;

fn compare_file_names(a: &std::path::Path, b: &std::path::Path) -> std::cmp::Ordering {
    let a = a.file_name().unwrap_or_default().to_string_lossy();
    let b = b.file_name().unwrap_or_default().to_string_lossy();
    natord::compare_ignore_case(&a, &b)
}

struct Tool {
    key: &'static str,
    title: &'static str,
    icon: fn(&Glyphs<'_>) -> Image,
    bind: fn(&AppWindow),
}

const TOOLS: &[Tool] = &[
    Tool { key: "merge", title: "合并 PDF", icon: |g| g.get_merge(), bind: merge::bind },
    Tool { key: "images_pdf", title: "图片合并为PDF", icon: |g| g.get_images_pdf(), bind: images_pdf::bind },
    Tool { key: "split", title: "拆分 PDF", icon: |g| g.get_split(), bind: split::bind },
    Tool { key: "extract", title: "提取页面", icon: |g| g.get_extract(), bind: extract::bind },
    Tool { key: "reorder", title: "重排页面", icon: |g| g.get_reorder(), bind: reorder::bind },
    Tool { key: "impose", title: "多页拼版", icon: |g| g.get_impose(), bind: impose::bind },
    Tool { key: "blank", title: "删除空白页", icon: |g| g.get_blank(), bind: blank::bind },
    Tool { key: "export_images", title: "PDF 转图片", icon: |g| g.get_export_images(), bind: export_images::bind },
    Tool { key: "password", title: "PDF 密码", icon: |g| g.get_password(), bind: password::bind },
    Tool { key: "office", title: "Office 转 PDF", icon: |g| g.get_office(), bind: office::bind },
    Tool { key: "width", title: "统一页宽", icon: |g| g.get_width(), bind: width::bind },
    Tool { key: "outline", title: "PDF 转曲", icon: |g| g.get_outline(), bind: outline::bind },
    Tool { key: "flatten", title: "PDF 扁平化", icon: |g| g.get_flatten(), bind: flatten::bind },
];

pub(crate) fn install(window: &AppWindow) {
    let mut cards = Vec::with_capacity(TOOLS.len());
    let glyphs = window.global::<Glyphs>();
    for tool in TOOLS {
        cards.push(ToolCard {
            key: tool.key.into(),
            title: tool.title.into(),
            icon: (tool.icon)(&glyphs),
        });
        (tool.bind)(window);
    }
    window.set_active_tool(cards[0].clone());
    window.set_tools(ModelRc::from(Rc::new(VecModel::from(cards))));
}
