use crate::AppWindow;
use std::{io, thread};

/// The caller supplies the originating tool's completion handler. Switching
/// workspaces never reroutes a result, and closing the window drops delivery.
pub(crate) fn run<T: Send + 'static>(
    window: slint::Weak<AppWindow>,
    work: impl FnOnce() -> T + Send + 'static,
    finish: impl FnOnce(AppWindow, T) + Send + 'static,
) -> io::Result<()> {
    thread::Builder::new()
        .name("pdf-task".into())
        .spawn(move || {
            let result = work();
            let _ = window.upgrade_in_event_loop(move |window| finish(window, result));
        })
        .map(drop)
}
