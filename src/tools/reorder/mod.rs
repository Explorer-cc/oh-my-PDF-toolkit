use super::page_tools::editor::{Editor, Options, bind_editor};
use crate::ReorderState;

bind_editor!(ReorderState, Reorder, options, update);

fn options(state: &ReorderState<'_>, _op: &str) -> Result<Options, String> {
    Ok(Options {
        selector: state.get_selector().to_string(),
        mode: state.get_mode(),
        replace: state.get_replacement() as usize,
        ..Default::default()
    })
}

fn update(state: &ReorderState<'_>, editor: &Editor, op: &str) {
    if matches!(
        op,
        "clear" | "refresh" | "reverse" | "save" | "pick" | "jump" | "move" | "replace"
    ) {
        state.set_selector(editor.manual_order().into())
    }
}
