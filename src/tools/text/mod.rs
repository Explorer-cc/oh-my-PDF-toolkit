use crate::{AppWindow, TextState, jobs, pdf};
use rfd::FileDialog;
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    io::Write,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};

type Pages = Vec<(usize, String)>;
/// PDF drawing commands can place later lines before earlier ones. Keep each
/// run's Unicode and spacing intact, using its baseline to group horizontal
/// writing. Keep PDFium's native result for vertical, RTL and unmapped text.
fn reading_order(text: &pdfium_render::prelude::PdfPageText<'_>, native: &str) -> Option<String> {
    struct Run {
        x: f32,
        y: f32,
        end: f32,
        em: f32,
        text: String,
    }
    let mut runs = Vec::<Run>::new();
    let mut break_line = true;
    let mut expected = native.chars().filter(|c| !c.is_whitespace());
    if text.len() > 250_000 {
        return None;
    }
    for glyph in text.chars().iter() {
        let c = glyph.unicode_char()?;
        if c == '\n' || c == '\r' {
            break_line = true;
            continue;
        }
        if c.is_whitespace() {
            if !break_line && let Some(run) = runs.last_mut() {
                run.text.push(c)
            }
            continue;
        }
        if expected.next() != Some(c)
            || matches!(c,'\u{0590}'..='\u{08FF}'|'\u{FB1D}'..='\u{FDFF}'|'\u{FE70}'..='\u{FEFF}')
        {
            return None;
        }
        let (x, y) = glyph.origin().ok()?;
        let (x, y) = (x.value, y.value);
        let angle = glyph.angle_degrees().ok()?;
        if !x.is_finite() || !y.is_finite() || angle.to_radians().cos() < 0.997 {
            return None;
        }
        if !break_line
            && let Some(run) = runs.last_mut()
            && (y - run.y).abs() < run.em * 0.35
            && x >= run.end - run.em * 0.25
            && x - run.end < run.em * 2.0
        {
            run.text.push(c);
            run.end = x;
        } else {
            let em = glyph.scaled_font_size().value.abs().clamp(1., 200.);
            runs.push(Run {
                x,
                y,
                end: x,
                em,
                text: c.to_string(),
            });
            break_line = false;
        }
    }
    if expected.next().is_some() || runs.len() < 2 {
        return None;
    }
    runs.sort_by(|a, b| b.y.total_cmp(&a.y));
    let mut out = String::new();
    let mut i = 0;
    while i < runs.len() {
        let mut j = i + 1;
        while j < runs.len() && runs[i].y - runs[j].y <= runs[i].em.min(runs[j].em) * 0.35 {
            j += 1;
        }
        runs[i..j].sort_by(|a, b| a.x.total_cmp(&b.x));
        if i > 0 {
            out.push('\n');
        }
        for (k, run) in runs[i..j].iter().enumerate() {
            if k > 0 {
                out.push(' ');
            }
            out.push_str(run.text.trim());
        }
        i = j;
    }
    Some(out)
}

fn extract(path: &Path, selector: &str) -> Result<Pages, String> {
    let doc = pdf::render::Document::open(path)?;
    let mut result = vec![];
    for i in pdf::pages(selector, doc.len())? {
        let page = doc.page(i)?;
        let text = page.text().map_err(|e| format!("第 {} 页：{e}", i + 1))?;
        // PDFium's text-page engine synthesizes spaces and line breaks from glyph positions.
        let content = text.all().replace("\r\n", "\n").replace('\r', "\n");
        let ordered = reading_order(&text, &content).unwrap_or(content);
        result.push((i + 1, ordered.trim().to_owned()));
    }
    if result.iter().all(|(_, s)| s.is_empty()) {
        return Err("选中页面没有文字层，可检查是否为扫描件。".into());
    }
    Ok(result)
}
fn format_pages(data: &Pages, separator: i32, keep: bool) -> String {
    let mut out = String::new();
    for (i, (page, s)) in data.iter().enumerate() {
        if i > 0 {
            out.push_str(match separator {
                0 => "\n\n",
                1 => "\n\n────────────\n\n",
                _ if keep => "\n",
                _ => " ",
            });
        }
        if separator == 0 {
            out.push_str(&format!("第 {page} 页\n"))
        }
        if keep {
            out.push_str(s)
        } else {
            out.push_str(&s.lines().map(str::trim).collect::<Vec<_>>().join(" "))
        }
    }
    out
}
fn refresh(s: &TextState<'_>, cache: &Pages) {
    if cache.is_empty() {
        return;
    }
    let out = format_pages(cache, s.get_separator(), s.get_paragraphs());
    s.set_message(format!("共 {} 页 · {} 字符", cache.len(), out.chars().count()).into());
    s.set_result(out.into());
}
fn export(path: &Path, text: &str) -> Result<String, String> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or("请选择保存位置")?)
        .map_err(|e| e.to_string())?;
    write!(tmp, "\u{feff}{text}").map_err(|e| e.to_string())?;
    tmp.persist_noclobber(path)
        .map_err(|e| format!("未覆盖已有文件：{}", e.error))?;
    Ok(format!("已保存 {}", path.display()))
}

pub(crate) fn bind(w: &AppWindow) {
    let state = w.global::<TextState>();
    let source = Rc::new(RefCell::new(PathBuf::new()));
    let cache = Arc::new(Mutex::new(Pages::new()));
    let (weak, data) = (w.as_weak(), cache.clone());
    state.on_invalidate(move || {
        if let Some(win) = weak.upgrade() {
            data.lock().unwrap().clear();
            let s = win.global::<TextState>();
            s.set_result("".into());
            s.set_message("".into());
        }
    });
    let (weak, path) = (w.as_weak(), source.clone());
    state.on_pick(move || {
        let Some(win) = weak.upgrade() else {
            return;
        };
        let s = win.global::<TextState>();
        if let Some(p) = FileDialog::new()
            .add_filter("PDF 文档", &["pdf"])
            .pick_file()
        {
            s.invoke_invalidate();
            s.set_source(p.to_string_lossy().as_ref().into());
            path.replace(p);
        }
    });
    let (weak, data) = (w.as_weak(), cache.clone());
    state.on_refresh(move || {
        if let Some(win) = weak.upgrade() {
            refresh(&win.global::<TextState>(), &data.lock().unwrap());
        }
    });
    let weak = w.as_weak();
    state.on_extract(move || {
        let Some(win) = weak.upgrade() else {
            return;
        };
        let s = win.global::<TextState>();
        if s.get_busy() {
            return;
        }
        s.invoke_invalidate();
        s.set_busy(true);
        s.set_message("正在读取文字层…".into());
        let path = source.borrow().clone();
        let selector = s.get_pages().to_string();
        let data = cache.clone();
        if let Err(e) = jobs::run(
            win.as_weak(),
            move || extract(&path, &selector),
            move |win, res| {
                let s = win.global::<TextState>();
                s.set_busy(false);
                match res {
                    Ok(pages) => {
                        refresh(&s, &pages);
                        *data.lock().unwrap() = pages;
                    }
                    Err(e) => s.set_message(e.into()),
                }
            },
        ) {
            s.set_busy(false);
            s.set_message(e.to_string().into())
        }
    });
    let weak = w.as_weak();
    let clipboard = Arc::new(Mutex::new(None));
    state.on_output(move |save| {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<TextState>();
        let path = if save {
            let Some(p) = FileDialog::new()
                .set_file_name("提取文本.txt")
                .add_filter("文本", &["txt"])
                .save_file()
            else {
                return;
            };
            Some(p)
        } else {
            None
        };
        let text = s.get_result().to_string();
        let clipboard = clipboard.clone();
        s.set_busy(true);
        if let Err(e) = jobs::run(
            win.as_weak(),
            move || {
                if let Some(p) = path {
                    return export(&p, &text);
                }
                let mut clip = clipboard.lock().map_err(|_| "无法访问剪贴板")?;
                if clip.is_none() {
                    *clip = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?)
                }
                clip.as_mut()
                    .unwrap()
                    .set_text(text)
                    .map_err(|e| e.to_string())?;
                Ok("已复制全文".into())
            },
            |win, result| {
                let s = win.global::<TextState>();
                s.set_busy(false);
                s.set_message(result.unwrap_or_else(|e| e).into());
            },
        ) {
            s.set_busy(false);
            s.set_message(e.to_string().into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_numbers_and_utf8_text_are_preserved() {
        let p = extract(Path::new("src/tools/page_tools/testdata/labels.pdf"), "3,1").unwrap();
        assert_eq!(format_pages(&p, 0, true), "第 3 页\nC\n\n第 1 页\nA");
        assert_eq!(format_pages(&p, 2, false), "C A");
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("结果.txt");
        export(&out, "你好").unwrap();
        assert!(export(&out, "again").is_err());
        assert_eq!(std::fs::read_to_string(out).unwrap(), "\u{feff}你好");
    }

    #[test]
    fn visual_order_wins_when_the_lower_line_was_drawn_first() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("inverse.pdf");
        crate::pdf::fixture::pdf(
            &path,
            &[(
                320,
                200,
                "BT /F1 12 Tf 25 15 Td (Last line) Tj ET BT /F1 12 Tf 25 150 Td (First line) Tj ET",
            )],
        );
        let pages = extract(&path, "").unwrap();
        assert_eq!(pages[0].1, "First line\nLast line");
        assert_eq!(format_pages(&pages, 2, false), "First line Last line");
    }
}
