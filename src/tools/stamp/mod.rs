use crate::{AppWindow, StampState};
use slint::ComponentHandle;

pub(crate) fn bind(window: &AppWindow) {
    let state = window.global::<StampState>();
    state.set_options(super::marks::defaults(false));
    let draft = super::marks::Draft::new(window, false);
    state.on_action(move |id| draft.action(id.as_str()));
}
