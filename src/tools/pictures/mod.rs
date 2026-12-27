use crate::{
    AppWindow, PictureRow, PicturesState, jobs,
    pdf::pictures::{self, Album},
};
use rfd::FileDialog;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, VecModel};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Draft {
    path: PathBuf,
    album: Option<Arc<Album>>,
    chosen: Vec<bool>,
    offset: usize,
}
impl Draft {
    fn refresh(&self, s: &PicturesState<'_>) {
        let mut rows = vec![];
        if let Some(album) = &self.album {
            for (i, p) in album.items.iter().enumerate().skip(self.offset).take(8) {
                let bitmap = s
                    .get_rows()
                    .row_data(i - self.offset)
                    .filter(|row| row.id == i as i32)
                    .map(|row| row.bitmap)
                    .or_else(|| {
                        p.thumb().map(|thumb| {
                            Image::from_rgb8(SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                                thumb.as_raw(),
                                thumb.width(),
                                thumb.height(),
                            ))
                        })
                    })
                    .unwrap_or_default();
                rows.push(PictureRow {
                    id: i as i32,
                    bitmap,
                    selected: self.chosen[i],
                    label: format!(
                        "第 {} 页",
                        p.pages
                            .iter()
                            .map(|p| p.to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                    .into(),
                    size: format!("{} × {}", p.width, p.height).into(),
                });
            }
        }
        s.set_count(self.chosen.len() as i32);
        s.set_offset(self.offset as i32);
        s.set_selected(self.chosen.iter().filter(|b| **b).count() as i32);
        s.set_rows(ModelRc::new(VecModel::from(rows)));
    }
}
pub(crate) fn bind(w: &AppWindow) {
    let weak = w.as_weak();
    let state = Arc::new(Mutex::new(Draft::default()));
    w.global::<PicturesState>().on_act(move |action, index| {
        let Some(win) = weak.upgrade() else { return };
        let s = win.global::<PicturesState>();
        if s.get_busy() {
            return;
        }
        let mut d = state.lock().unwrap();
        match action.as_str() {
            "pick" => {
                let Some(p) = FileDialog::new()
                    .add_filter("PDF 文档", &["pdf"])
                    .pick_file()
                else {
                    return;
                };
                s.set_source(p.to_string_lossy().as_ref().into());
                s.set_message("".into());
                *d = Draft {
                    path: p,
                    ..Default::default()
                };
            }
            "scan" => {
                let p = d.path.clone();
                let min = (s.get_min_w() as u32, s.get_min_h() as u32);
                let dedup = s.get_dedup();
                let data = state.clone();
                *d = Draft {
                    path: p.clone(),
                    ..Default::default()
                };
                d.refresh(&s);
                s.set_busy(true);
                s.set_message("扫描中…".into());
                if let Err(e) = jobs::run(
                    win.as_weak(),
                    move || pictures::scan(&p, min, dedup),
                    move |win, result| {
                        let s = win.global::<PicturesState>();
                        s.set_busy(false);
                        match result {
                            Ok(album) => {
                                let mut draft = data.lock().unwrap();
                                s.set_message(
                                    format!(
                                        "找到 {} 张，跳过 {} 个超限或无法解码的对象。",
                                        album.items.len(),
                                        album.skipped
                                    )
                                    .into(),
                                );
                                draft.chosen = vec![true; album.items.len()];
                                draft.album = Some(Arc::new(album));
                                draft.refresh(&s);
                            }
                            Err(e) => s.set_message(e.into()),
                        }
                    },
                ) {
                    s.set_busy(false);
                    s.set_message(e.to_string().into());
                }
                return;
            }
            "toggle" => {
                if let Some(v) = d.chosen.get_mut(index as usize) {
                    *v = !*v;
                }
                if let Some(p) = d.album.as_ref().and_then(|a| a.items.get(index as usize)) {
                    s.set_message(format!("来源页码 {:?}", p.pages).into());
                }
            }
            "prev" => d.offset = d.offset.saturating_sub(8),
            "next" if d.offset + 8 < d.chosen.len() => d.offset += 8,
            "all" | "none" => d.chosen.fill(action == "all"),
            "save" => {
                let Some(album) = d.album.clone() else { return };
                let plan: Vec<_> = if index < 0 {
                    let Some(dir) = FileDialog::new().pick_folder() else {
                        return;
                    };
                    album
                        .items
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| d.chosen[*i])
                        .map(|(i, p)| (i, dir.join(p.path.file_name().unwrap())))
                        .collect()
                } else {
                    let Some(p) = album.items.get(index as usize) else {
                        return;
                    };
                    let ext = p.path.extension().unwrap().to_string_lossy();
                    let Some(path) = FileDialog::new()
                        .add_filter("图片", &[ext.as_ref()])
                        .set_file_name(p.path.file_name().unwrap().to_string_lossy())
                        .save_file()
                    else {
                        return;
                    };
                    vec![(index as usize, path)]
                };
                s.set_busy(true);
                if let Err(e) = jobs::run(
                    win.as_weak(),
                    move || {
                        let mut report = vec![];
                        let mut ok = 0;
                        for (i, path) in &plan {
                            match pictures::copy(&album.items[*i], path) {
                                Ok(()) => ok += 1,
                                Err(e) => report.push(e),
                            }
                        }
                        format!(
                            "已保存 {ok} 张，失败 {} 张。{}",
                            report.len(),
                            report.join("\n")
                        )
                    },
                    |win, msg| {
                        let s = win.global::<PicturesState>();
                        s.set_busy(false);
                        s.set_message(msg.into());
                    },
                ) {
                    s.set_busy(false);
                    s.set_message(e.to_string().into());
                }
                return;
            }
            _ => return,
        }
        d.refresh(&s);
    });
}
