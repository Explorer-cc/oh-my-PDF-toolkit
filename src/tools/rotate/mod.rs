use super::page_tools::editor::{Editor, Options, bind_editor};
use crate::RotateState;

bind_editor!(RotateState, Rotate, options, update);

fn options(state: &RotateState<'_>, _op: &str) -> Result<Options, String> {
    Ok(Options {
        selector: state.get_selector().to_string(),
        mode: state.get_mode(),
        angle: state.get_angle(),
        ..Default::default()
    })
}

fn update(state: &RotateState<'_>, _editor: &Editor, op: &str) {
    if op == "mark" {
        state.set_mode(4)
    }
}
