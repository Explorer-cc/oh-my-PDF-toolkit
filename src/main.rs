#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod jobs;
mod pdf;
mod tools;

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let window = AppWindow::new()?;
    tools::install(&window);
    window.run()
}
