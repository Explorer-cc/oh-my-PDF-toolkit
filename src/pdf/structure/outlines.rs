use super::{Pdf, Result, next_name};
use crate::pdf::{MergeInput, merge};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

const MAX_LEVEL: usize = 48;
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Entry {
    pub title: String,
    pub page: usize,
    pub level: usize,
    pub rgb: [u8; 3],
    pub flags: u8,
    pub open: bool,
    /// Only the PDF view operands follow the page reference. Object IDs
    /// must be looked up afresh after copying pages into another document.
    pub view: Vec<Value>,
    pub uri: Option<String>,
}

fn valid_view(view: &[Value]) -> bool {
    let Some((kind, args)) = view.split_first() else {
        return true;
    };
    let len = match kind.as_str() {
        Some("/XYZ") => 3,
        Some("/FitB" | "/Fit") => 0,
        Some("/FitH" | "/FitV" | "/FitBH" | "/FitBV") => 1,
        Some("/FitR") => 4,
        _ => return false,
    };
    args.len() == len && args.iter().all(|v| v.is_number() || v.is_null())
}
fn supported_link(uri: &str) -> bool {
    !uri.chars().any(char::is_control)
        && uri.len() <= 8192
        && ["https://", "http://", "mailto:"].iter().any(|prefix| {
            uri.get(..prefix.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
        })
}

pub(crate) fn color(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}
pub(crate) fn parse_color(text: &str) -> Result<[u8; 3]> {
    let s = text.trim().trim_start_matches('#');
    if s.len() != 6 || !s.is_ascii() {
        return Err("颜色格式为 #12736A。".into());
    }
    let mut c = [0; 3];
    for (i, v) in c.iter_mut().enumerate() {
        *v = u8::from_str_radix(&s[i * 2..][..2], 16).map_err(|_| "颜色格式为 #12736A。")?;
    }
    Ok(c)
}

pub(super) fn entries(doc: &Pdf) -> Result<Vec<Entry>> {
    fn read(doc: &Pdf, rows: &Value, level: usize, out: &mut Vec<Entry>) -> Result<()> {
        for item in rows.as_array().into_iter().flatten() {
            if level > MAX_LEVEL {
                return Err("书签层级过深。".into());
            }
            let obj = doc.resolve(&item["object"]);
            let channel = |i: usize| {
                (doc.resolve(&obj["/C"])[i]
                    .as_f64()
                    .unwrap_or(0.)
                    .clamp(0., 1.)
                    * 255.)
                    .round() as u8
            };
            let action = doc.resolve(&obj["/A"]);
            let page = item["destpageposfrom1"].as_u64().unwrap_or(0) as usize;
            let destination = doc.resolve(if obj["/Dest"].is_null() {
                &action["/D"]
            } else {
                &obj["/Dest"]
            });
            let view = destination
                .as_array()
                .and_then(|a| a.get(1..))
                .filter(|v| {
                    page > 0 && valid_view(v) && v.first().and_then(Value::as_str) != Some("/Fit")
                })
                .unwrap_or_default()
                .to_vec();
            let uri = action["/URI"]
                .as_str()
                .and_then(|s| s.strip_prefix("u:"))
                .filter(|s| page == 0 && action["/S"] == "/URI" && supported_link(s))
                .map(str::to_owned);
            out.push(Entry {
                title: item["title"]
                    .as_str()
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or("未命名书签")
                    .to_owned(),
                page,
                view,
                uri,
                level,
                rgb: [channel(0), channel(1), channel(2)],
                flags: obj["/F"].as_u64().unwrap_or(0) as u8 & 3,
                open: item["open"].as_bool().unwrap_or(true),
            });
            read(doc, &item["kids"], level + 1, out)?;
        }
        Ok(())
    }
    let mut out = Vec::new();
    read(doc, &doc.data["outlines"], 1, &mut out)?;
    Ok(out)
}

pub(crate) fn load(input: &Path) -> Result<(usize, Vec<Entry>)> {
    let doc = Pdf::edit(input)?;
    Ok((doc.len(), entries(&doc)?))
}

pub(crate) fn validate(items: &[Entry], pages: usize) -> Result<()> {
    let mut prev = 0;
    for (i, e) in items.iter().enumerate() {
        if e.title.trim().is_empty()
            || e.page > pages
            || !valid_view(&e.view)
            || (!e.view.is_empty() && e.page == 0)
            || e.uri
                .as_ref()
                .is_some_and(|s| e.page != 0 || !supported_link(s))
            || !(1..=MAX_LEVEL.min(prev + 1)).contains(&e.level)
        {
            return Err(format!("第 {} 项的标题、页码或层级无效。", i + 1));
        }
        prev = e.level;
    }
    Ok(())
}

/// Set direct children in sibling order. /Count is the number of descendants
/// visible when expanded, excluding descendants hidden by closed folders.
fn children(
    doc: &mut Pdf,
    items: &[Entry],
    level: usize,
    at: &mut usize,
    parent: &str,
    node: &mut Value,
    open: bool,
) -> usize {
    let mut siblings = Vec::new();
    let mut visible = 0usize;
    while let Some(e) = items.get(*at).filter(|e| e.level == level) {
        let id = doc.alloc();
        let mut dict = json!({"/Title":format!("u:{}",e.title),"/Parent":parent,"/F":e.flags,
            "/C":e.rgb.map(|v|v as f64/255.)});
        if e.page > 0 {
            let mut destination = vec![doc.data["pages"][e.page - 1]["object"].clone()];
            if e.view.is_empty() {
                destination.push(json!("/Fit"))
            } else {
                destination.extend_from_slice(&e.view);
            }
            dict["/Dest"] = Value::Array(destination);
        } else if let Some(uri) = &e.uri {
            dict["/A"] = json!({"/S":"/URI","/URI":format!("u:{uri}")});
        }
        *at += 1;
        let descendants = children(doc, items, level + 1, at, &id, &mut dict, e.open);
        siblings.push((id, dict));
        visible += 1 + if e.open { descendants } else { 0 };
    }
    if siblings.is_empty() {
        return 0;
    }
    node["/First"] = json!(siblings[0].0);
    node["/Last"] = json!(siblings[siblings.len() - 1].0);
    node["/Count"] = json!(if open {
        visible as i64
    } else {
        -(visible as i64)
    });
    for (i, (id, dict)) in siblings.iter().enumerate() {
        let mut value = dict.clone();
        if i > 0 {
            value["/Prev"] = json!(siblings[i - 1].0);
        }
        if let Some(next) = siblings.get(i + 1) {
            value["/Next"] = json!(next.0);
        }
        doc.set(id, value);
    }
    visible
}

pub(super) fn patch(doc: &mut Pdf, items: &[Entry]) -> Result<()> {
    validate(items, doc.len())?;
    let (id, mut catalog) = doc.catalog()?;
    if items.is_empty() {
        catalog.as_object_mut().unwrap().remove("/Outlines");
        if catalog["/PageMode"] == "/UseOutlines" {
            catalog["/PageMode"] = json!("/UseNone");
        }
    } else {
        let root = doc.alloc();
        let mut tree = json!({"/Type":"/Outlines"});
        children(doc, items, 1, &mut 0, &root, &mut tree, true);
        doc.set(&root, tree);
        catalog["/Outlines"] = json!(root);
    }
    doc.set(&id, catalog);
    Ok(())
}

pub(crate) fn save(input: &Path, output: &Path, items: &[Entry]) -> Result<()> {
    let mut doc = Pdf::edit(input)?;
    patch(&mut doc, items)?;
    doc.write(output)
}

/// The destination must be a private, staged copy. A bookmark targeting a
/// removed page moves to the next retained page, or the last page at EOF.
pub(crate) fn restore_bookmarks(
    source: &Path,
    destination: &Path,
    retained: &[usize],
) -> Result<()> {
    let (total, mut items) = load(source)?;
    if items.is_empty() {
        return Ok(());
    }
    if retained.is_empty()
        || retained[0] == 0
        || retained.last().is_some_and(|n| *n > total)
        || retained.windows(2).any(|w| w[0] >= w[1])
    {
        return Err("保留页码无效。".into());
    }
    for e in &mut items {
        if e.page > 0 {
            e.page = (1 + retained.partition_point(|n| *n < e.page)).min(retained.len());
        }
    }
    let mut doc = Pdf::edit(destination)?;
    if retained.len() != doc.len() {
        return Err("书签和保留页数不匹配。".into());
    }
    patch(&mut doc, &items)?;
    let result = doc.modified()?;
    fs::copy(result, destination).map_err(|e| format!("更新书签失败：{e}"))?;
    Ok(())
}

pub(crate) fn read_import(path: &Path, pages: usize) -> Result<Vec<Entry>> {
    let s = fs::read_to_string(path).map_err(|e| format!("无法读取 UTF-8 书签文件：{e}"))?;
    let s = s.trim_start_matches('\u{feff}');
    let mut result = Vec::new();
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        let list: Vec<Value> =
            serde_json::from_str(s).map_err(|e| format!("JSON 格式错误：{e}"))?;
        for item in list {
            let number = |key: &str| {
                item[key]
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| format!("字段 {key} 缺失或格式不正确。"))
            };
            result.push(Entry {
                title: item["title"].as_str().unwrap_or("").into(),
                page: number("page")?,
                uri: item["uri"].as_str().map(str::to_owned),
                view: item["view"].as_array().cloned().unwrap_or_default(),
                level: number("level")?,
                rgb: parse_color(item["color"].as_str().unwrap_or("#000000"))?,
                flags: item["flags"].as_u64().unwrap_or(0) as u8 & 3,
                open: item["open"].as_bool().unwrap_or(true),
            });
        }
    } else {
        let mut indents = Vec::new();
        for (n, line) in s.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let indent: usize = line
                .chars()
                .take_while(|c| c.is_whitespace())
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum();
            while indents.last().is_some_and(|v| *v > indent) {
                indents.pop();
            }
            if indents.last() != Some(&indent) {
                indents.push(indent);
            }
            let bad = || {
                format!(
                    "第 {} 行格式错误。用缩进表示层级，标题后加空格和页码。",
                    n + 1
                )
            };
            let (title, number) = line
                .trim()
                .rsplit_once(char::is_whitespace)
                .ok_or_else(bad)?;
            let page = number
                .parse::<usize>()
                .ok()
                .filter(|v| *v > 0)
                .ok_or_else(bad)?;
            result.push(Entry {
                title: title.trim().to_owned(),
                page,
                level: indents.len(),
                open: true,
                ..Default::default()
            });
        }
    }
    if result.is_empty() {
        return Err("文件中没有书签。".into());
    }
    validate(&result, pages)?;
    Ok(result)
}

pub(crate) fn export(path: &Path, items: &[Entry]) -> Result<()> {
    let values=items.iter().map(|e|json!({"title":e.title,"page":e.page,"level":e.level,"color":color(e.rgb),"flags":e.flags,"open":e.open,"view":e.view,"uri":e.uri})).collect::<Vec<_>>();
    let temp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))
        .map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(temp.as_file(), &values).map_err(|e| e.to_string())?;
    temp.persist_noclobber(path)
        .map_err(|e| e.error.to_string())?;
    Ok(())
}

pub(crate) fn subtree_end(items: &[Entry], i: usize) -> usize {
    let level = items[i].level;
    i + 1
        + items[i + 1..]
            .iter()
            .take_while(|e| e.level > level)
            .count()
}

/// Positions are 1-based inclusive. A chapter extends through all its children,
/// ending before the next same-level or shallower node on a later page.
pub(crate) fn section(items: &[Entry], i: usize, total: usize) -> Option<(usize, usize)> {
    let after = subtree_end(items, i);
    // A folder bookmark has no destination. Use its first reachable child
    // and stop at the next branch, including folders without a page of their own.
    let start = items[i..after]
        .iter()
        .find(|e| e.page > 0 && e.page <= total)?
        .page;
    let boundary = items[after..].iter().find(|e| e.page > 0);
    let end = boundary.map_or(total, |e| e.page.saturating_sub(1).max(start));
    Some((start, end.min(total)))
}

fn safe_title(s: &str) -> String {
    let name = s
        .chars()
        .take(90)
        .map(|c| {
            if c.is_control() || "\\/:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect::<String>();
    let safe = name.trim_matches([' ', '.']);
    let first = safe
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if safe.is_empty()
        || matches!(
            first.as_str(),
            "NUL" | "CON" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
        )
        || first
            .strip_prefix("COM")
            .or_else(|| first.strip_prefix("LPT"))
            .is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
    {
        format!("章节_{safe}")
    } else {
        safe.into()
    }
}

pub(crate) struct Chapters {
    pub selected: Vec<bool>,
    pub numbered: bool,
    pub hierarchy: bool,
}

pub(crate) fn split(
    input: &Path,
    folder: &Path,
    items: &[Entry],
    plan: &Chapters,
) -> Result<String> {
    // Pin all chapters to one snapshot, including the content used to
    // validate the outline selection and resolve named destinations.
    let doc = Pdf::edit(input)?;
    let total = doc.len();
    let current = entries(&doc)?;
    let input = doc.dir.path().join("source.pdf");
    if current != items {
        return Err("文档书签已更改，请重新打开。".into());
    }
    let count = plan.selected.iter().filter(|v| **v).count();
    if count == 0 {
        return Err("请至少选择一个可定位的书签。".into());
    }
    let digits = count.to_string().len().max(2);
    let mut path = Vec::new();
    let mut reports = Vec::new();
    let mut ok = 0;
    for (i, e) in items.iter().enumerate() {
        path.truncate(e.level - 1);
        path.push(safe_title(&e.title));
        if plan.selected.get(i) != Some(&true) {
            continue;
        }
        let Some((start, end)) = section(items, i, total) else {
            continue;
        };
        let mut name = if plan.hierarchy {
            path.join(" - ")
        } else {
            safe_title(&e.title)
        };
        // Keep the actual chapter title even for deeply nested Chinese names.
        // Leave room under 255 bytes for the sequence number and collision suffix.
        if name.len() > 208 {
            let mut offset = name.len() - 204;
            while !name.is_char_boundary(offset) {
                offset += 1;
            }
            name = format!("…{}", &name[offset..]);
        }
        if plan.numbered {
            name = format!("{:0digits$} {name}", reports.len() + 1);
        }
        let operation = || -> Result<String> {
            let output = next_name(folder, &name)?;
            let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
            let pdf = temp.path().join("chapter.pdf");
            let warning = merge(
                &[MergeInput {
                    path: input.to_owned(),
                    pages: format!("{start}-{end}"),
                }],
                &pdf,
            )?;
            super::publish(&pdf, &output)?;
            Ok(format!(
                "{}  {}",
                output.display(),
                warning.unwrap_or_default()
            ))
        };
        match operation() {
            Ok(s) => {
                reports.push(s);
                ok += 1
            }
            Err(e) => reports.push(format!("{name}  失败：{e}")),
        }
    }
    Ok(format!(
        "成功 {ok} 份，失败 {} 份\n{}",
        count - ok,
        reports.join("\n")
    ))
}
