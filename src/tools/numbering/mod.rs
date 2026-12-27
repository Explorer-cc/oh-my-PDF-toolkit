use crate::{AppWindow, NumberingState};
use slint::ComponentHandle;

pub(crate) fn bind(window: &AppWindow) {
    let state = window.global::<NumberingState>();
    state.set_options(super::marks::defaults(true));
    let draft = super::marks::Draft::new(window, true);
    state.on_action(move |id| draft.action(id.as_str()));
}
