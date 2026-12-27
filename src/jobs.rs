use crate::AppWindow;
use std::{io, thread};

/// The caller supplies the originating tool's completion handler. Switching
/// workspaces never reroutes a result, and closing the window drops delivery.
pub(crate) fn run<T: Send + 'static>(
    window: slint::Weak<AppWindow>,
    work: impl FnOnce() -> T + Send + 'static,
    finish: impl FnOnce(AppWindow, T) + Send + 'static,
) -> io::Result<()> {
    #[cfg(all(test, feature = "ui-tests"))]
    if crate::test_io::driving() {
        // Tests pump the completion queue explicitly, after the pointer handler
        // has returned and released its draft. Work still runs on a worker.
        let worker = thread::Builder::new()
            .name("pdf-test-task".into())
            .spawn(work)?;
        crate::test_io::enqueue(move || {
            let result = worker.join().expect("后台任务异常");
            if let Some(window) = window.upgrade() {
                finish(window, result)
            }
        });
        return Ok(());
    }
    thread::Builder::new()
        .name("pdf-task".into())
        .spawn(move || {
            let result = work();
            let _ = window.upgrade_in_event_loop(move |window| finish(window, result));
        })
        .map(drop)
}
