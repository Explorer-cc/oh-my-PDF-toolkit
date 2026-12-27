use super::page_tools::editor::{Editor, Options, bind_editor, millimeters};
use crate::ImagesPdfState;

bind_editor!(ImagesPdfState, Images, options, update);

fn options(state: &ImagesPdfState<'_>, op: &str) -> Result<Options, String> {
    if op == "clear" {
        return Ok(Options::default());
    }
    let mut paper = match state.get_paper() {
        1 => Some([210., 297.]),
        2 => Some([297., 420.]),
        3 => Some([
            millimeters(&state.get_mm_width(), 1.)?,
            millimeters(&state.get_mm_height(), 1.)?,
        ]),
        _ => None,
    };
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
