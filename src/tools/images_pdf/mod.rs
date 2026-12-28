use super::page_tools::editor::{Editor, Options, bind_editor, millimeters};
use crate::{ImagesPdfState, pdf::page_edit::images::paper_dpi_limit};

bind_editor!(ImagesPdfState, Images, options, update, setup);

fn paper_size(paper: i32, width: &str, height: &str) -> Result<Option<[f64; 2]>, String> {
    Ok(match paper {
        1 => Some([210., 297.]),
        2 => Some([297., 420.]),
        3 => Some([millimeters(width, 1.)?, millimeters(height, 1.)?]),
        _ => None,
    })
}

fn setup(state: &ImagesPdfState<'_>) {
    state.on_paper_limit(
        |paper, width, height| match paper_size(paper, &width, &height) {
            Ok(Some(size)) => paper_dpi_limit(size) as i32,
            Ok(None) => 1200,
            Err(_) => 0,
        },
    );
}

fn options(state: &ImagesPdfState<'_>, op: &str) -> Result<Options, String> {
    if op == "clear" {
        return Ok(Options::default());
    }
    let mut paper = paper_size(
        state.get_paper(),
        &state.get_mm_width(),
        &state.get_mm_height(),
    )?;
    if matches!(op, "save" | "refresh") && state.get_dpi() > state.get_dpi_limit() {
        return Err(format!(
            "当前纸张最高支持 {} DPI，请降低分辨率。",
            state.get_dpi_limit()
        ));
    }
    if let Some(size) = paper.as_mut()
        && (size[0] > size[1]) != (state.get_side() == 1)
    {
        size.swap(0, 1)
    }
    let margin = [
        millimeters(&state.get_top(), 0.)?,
        millimeters(&state.get_right(), 0.)?,
        millimeters(&state.get_bottom(), 0.)?,
        millimeters(&state.get_left(), 0.)?,
    ];
    Ok(Options {
        layout: crate::pdf::page_edit::images::Layout {
            paper,
            margin,
            dpi: state.get_dpi() as u32,
            center: state.get_center(),
            fit: state.get_fit(),
        },
        ..Default::default()
    })
}

fn update(state: &ImagesPdfState<'_>, editor: &Editor, op: &str) {
    if matches!(
        op,
        "pick" | "rotate" | "refresh" | "next" | "prev" | "move" | "jump" | "reverse" | "sort"
    ) {
        state.set_ready(editor.ready)
    }
    if op == "remove" {
        state.set_ready(editor.ready)
    }
}

#[cfg(test)]
mod tests;
