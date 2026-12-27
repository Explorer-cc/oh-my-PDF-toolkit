use super::page_tools::editor::{Editor, Options, bind_editor, millimeters};
use crate::InsertState;

bind_editor!(InsertState, Insert, options, update);

fn options(state: &InsertState<'_>, op: &str) -> Result<Options, String> {
    let mut options = Options {
        selector: state.get_selector().to_string(),
        mode: state.get_mode(),
        before: state.get_side() == 1,
        ..Default::default()
    };
    if matches!(op, "plan" | "save") {
        options.layout.paper = match state.get_paper() {
            1 => Some([210., 297.]),
            2 => Some([215.9, 279.4]),
            3 => Some([
                millimeters(&state.get_mm_width(), 1.)?,
                millimeters(&state.get_mm_height(), 1.)?,
            ]),
            _ => None,
        };
    }
    Ok(options)
}

fn update(state: &InsertState<'_>, editor: &Editor, op: &str) {
    if op == "mark" {
        state.set_mode(3)
    }
    if matches!(op, "pick" | "mark" | "unmark" | "plan" | "restore") {
        state.set_ready(editor.ready)
    }
}
