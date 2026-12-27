use super::page_tools::editor::{Editor, Options, bind_editor};
use crate::DeleteState;

bind_editor!(DeleteState, Delete, options, update);

fn options(state: &DeleteState<'_>, _op: &str) -> Result<Options, String> {
    Ok(Options {
        selector: state.get_selector().to_string(),
        ..Default::default()
    })
}

fn update(_state: &DeleteState<'_>, _editor: &Editor, _op: &str) {}
