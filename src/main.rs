#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

// Only UI test binaries replace native dialogs and the system clipboard.
#[cfg(all(test, feature = "ui-tests"))]
extern crate self as arboard;
#[cfg(all(test, feature = "ui-tests"))]
extern crate self as rfd;
#[cfg(all(test, feature = "ui-tests"))]
mod test_io;
#[cfg(all(test, feature = "ui-tests"))]
pub(crate) use test_io::{Clipboard, FileDialog, ImageData};

mod jobs;
mod pdf;
mod tools;

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    #[cfg(target_os = "windows")]
    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(|attributes| {
            use slint::winit_030::winit::platform::windows::{Color, WindowAttributesExtWindows};

            // Match the workspace and heading colors in ui/app.slint on Windows 11.
            attributes
                .with_title_background_color(Some(Color::from_rgb(0xf7, 0xf6, 0xf2)))
                .with_title_text_color(Color::from_rgb(0x19, 0x2e, 0x31))
        })
        .select()?;

    let window = AppWindow::new()?;
    tools::install(&window);
    window.run()
}
