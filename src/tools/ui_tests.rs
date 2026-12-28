use super::*;
use slint::{
    Model, PhysicalSize,
    platform::{
        self, Platform, PlatformError, WindowAdapter,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};
use std::rc::Rc;

struct LocalScreen(Rc<MinimalSoftwareWindow>);
impl Platform for LocalScreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

#[test]
fn sidebar_resizes_without_losing_workspace_or_search() {
    use slint::{
        LogicalPosition,
        platform::{Key, PointerEventButton, WindowEvent},
    };
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    platform::set_platform(Box::new(LocalScreen(screen.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    install(&ui);
    assert_eq!(ui.get_app_version(), env!("CARGO_PKG_VERSION"));
    ui.show().unwrap();
    let window = ui.window();
    let draw = |name: &str| {
        platform::update_timers_and_animations();
        window.request_redraw();
        let PhysicalSize { width, height } = window.size();
        let mut buf = vec![slint::Rgb8Pixel::default(); (width * height) as usize];
        screen.draw_if_needed(|renderer| {
            renderer.render(&mut buf, width as usize);
        });
        if !name.is_empty() && std::env::var_os("TOOLKIT_TEST_SCREENS").is_some() {
            let dir = std::path::Path::new("target/workspace-previews");
            std::fs::create_dir_all(dir).unwrap();
            image::RgbImage::from_fn(width, height, |x, y| {
                let p = buf[(y * width + x) as usize];
                image::Rgb([p.r, p.g, p.b])
            })
            .save(dir.join(format!("sidebar-{name}.png")))
            .unwrap();
        }
    };
    let pointer = |x, y| LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    let click = |x, y| {
        let position = pointer(x, y);
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    let key = |key: Key| {
        let text = slint::SharedString::from(key);
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    };
    let drag = |from, to| {
        let position = pointer(from, 280.);
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        for x in [(from + to) / 2., to] {
            window.dispatch_event(WindowEvent::PointerMoved {
                position: pointer(x, 280.),
            });
            draw("");
        }
        window.dispatch_event(WindowEvent::PointerReleased {
            position: pointer(to, 280.),
            button,
        });
    };

    screen.set_size(PhysicalSize::new(1024, 720));
    draw("default");
    assert_eq!(ui.get_sidebar_width(), 184.);
    ui.set_tool_query("解密".into());
    // Grab away from the centre and check intermediate updates before releasing.
    window.dispatch_event(WindowEvent::PointerPressed {
        position: pointer(181., 180.),
        button,
    });
    for (x, expected) in [(215., 218.), (264., 267.), (530., 320.), (257., 260.)] {
        window.dispatch_event(WindowEvent::PointerMoved {
            position: pointer(x, 180.),
        });
        draw("");
        assert_eq!(ui.get_sidebar_width(), expected);
    }
    window.dispatch_event(WindowEvent::PointerReleased {
        position: pointer(257., 180.),
        button,
    });
    window.dispatch_event(WindowEvent::PointerMoved {
        position: pointer(402., 180.),
    });
    assert_eq!(ui.get_sidebar_width(), 260.);
    assert_eq!(ui.get_tool_query(), "解密");
    assert_eq!(ui.get_active_tool().key, "merge");
    screen.set_size(PhysicalSize::new(850, 650));
    draw("");
    assert_eq!(ui.get_sidebar_width(), 184.);
    screen.set_size(PhysicalSize::new(1024, 720));
    draw("");
    assert_eq!(ui.get_sidebar_width(), 260.);
    click(110., 124.);
    draw("");
    assert_eq!(ui.get_active_tool().key, "password");
    assert_eq!(ui.get_sidebar_width(), 260.);

    drag(260., 40.);
    assert_eq!(ui.get_sidebar_width(), 168.);
    draw("minimum");
    click(75., 696.);
    draw("about");
    key(Key::Escape);
    draw("");
    assert_eq!(ui.get_sidebar_width(), 168.);
    drag(168., 510.);
    assert_eq!(ui.get_sidebar_width(), 320.);
    draw("maximum");
    click(320., 360.);
    click(320., 360.);
    assert_eq!(ui.get_sidebar_width(), 184.);
    key(Key::RightArrow);
    assert_eq!(ui.get_sidebar_width(), 192.);
    key(Key::LeftArrow);
    assert_eq!(ui.get_sidebar_width(), 184.);
    key(Key::Home);
    assert_eq!(ui.get_sidebar_width(), 168.);
    key(Key::End);
    assert_eq!(ui.get_sidebar_width(), 320.);
    key(Key::Return);
    assert_eq!(ui.get_sidebar_width(), 184.);

    window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
    screen.set_size(PhysicalSize::new(1536, 1080));
    draw("");
    drag(184., 244.);
    assert_eq!(ui.get_sidebar_width(), 244.);
    draw("150");
    ui.hide().unwrap();
}

#[test]
fn installed_workspaces_render_at_both_window_sizes() {
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    platform::set_platform(Box::new(LocalScreen(screen.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    install(&ui);
    let groups = ui.get_groups();
    assert_eq!(groups.row_count(), 7);
    assert_eq!(ui.get_active_tool().key, "merge");
    assert_eq!(ui.get_open_group(), "combine");
    let mut keys = std::collections::BTreeSet::new();
    let mut cards = Vec::new();
    for group in groups.iter() {
        assert!(keys.insert(group.key.to_string()));
        assert!((1..=6).contains(&group.cards.row_count()));
        for card in group.cards.iter() {
            assert!(keys.insert(card.key.to_string()));
            assert_eq!(card.group_key, group.key);
            cards.push(card);
        }
    }
    assert_eq!(cards.len(), 30);
    assert_eq!(cards[0].key, "merge");
    assert_eq!(cards[1].key, "images_pdf");
    for (term, first) in [
        ("解密", "password"),
        ("  bAtEs ", "numbering"),
        ("PDF 转图片", "export_images"),
        ("插入空白页", "insert"),
    ] {
        assert_eq!(
            ui.invoke_find_tools(term.into()).row_data(0).unwrap().key,
            first
        );
    }
    assert_eq!(ui.invoke_find_tools("水印".into()).row_count(), 2);
    assert_eq!(ui.invoke_find_tools("无此工具".into()).row_count(), 0);
    ui.show().unwrap();
    let capture = std::env::var_os("TOOLKIT_TEST_SCREENS").is_some();
    let password = ui.global::<crate::PasswordState>();
    let numbering = ui.global::<crate::NumberingState>();
    let dimensions = ui.global::<crate::WidthState>();
    let images = ui.global::<crate::ImagesPdfState>();
    let compress = ui.global::<crate::CompressState>();
    for (width, height) in [(850, 650), (1024, 720)] {
        screen.set_size(PhysicalSize::new(width, height));
        let mut buf = vec![slint::Rgb8Pixel::default(); (width * height) as usize];
        if width == 850 {
            // Exercise both resolution warnings in the narrowest workspace.
            images.set_paper(1);
            images.set_dpi(1200);
            assert_eq!(images.get_dpi_limit(), 813);
            compress.set_mode(2);
            compress.set_dpi_limit(875);
            compress.set_dpi(1200);
        } else {
            images.set_paper(0);
            images.set_dpi(96);
            compress.set_mode(1);
            compress.set_dpi(150);
            compress.set_dpi_limit(-1);
            password.set_mode(2);
            dimensions.set_mode(6);
            dimensions.set_height_mm("345".into());
            let mut options = numbering.get_options();
            options.kind = 6;
            options.prefix = "AB".into();
            numbering.set_options(options);
        }
        for card in &cards {
            ui.set_open_group(card.group_key.clone());
            ui.set_active_tool(card.clone());
            platform::update_timers_and_animations();
            ui.window().request_redraw();
            let mut rendered = false;
            screen.draw_if_needed(|renderer| {
                renderer.render(&mut buf, width as usize);
                rendered = true;
            });
            assert!(rendered, "{}", card.key);
            assert!(
                buf.chunks_exact(width as usize)
                    .any(|row| row[210..].iter().any(|p| p.r < 125 && p.g < 145)),
                "blank workspace {}",
                card.key
            );
            if capture {
                let dir = std::path::Path::new("target/workspace-previews");
                std::fs::create_dir_all(dir).unwrap();
                let image = image::RgbImage::from_fn(width, height, |x, y| {
                    let p = buf[(y * width + x) as usize];
                    image::Rgb([p.r, p.g, p.b])
                });
                image
                    .save(dir.join(format!("{}-{width}.png", card.key)))
                    .unwrap();
            }
        }
    }
    use slint::{
        LogicalPosition,
        platform::{PointerEventButton, WindowEvent},
    };
    let window = ui.window();
    let redraw = || {
        platform::update_timers_and_animations();
        window.request_redraw();
        screen.draw_if_needed(|r| {
            r.render(&mut vec![slint::Rgb8Pixel::default(); 1024 * 720], 1024);
        });
    };
    let click = |x, y| {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        redraw();
    };
    ui.set_active_tool(cards[0].clone());
    ui.set_open_group("combine".into());
    redraw();
    // Click the last category. Browsing groups must leave the workspace alone.
    click(75., 541.);
    assert_eq!(ui.get_open_group(), "document");
    assert_eq!(ui.get_active_tool().key, "merge");
    click(75., 431.);
    assert_eq!(ui.get_active_tool().key, "password");
    click(75., 360.);
    assert_eq!(ui.get_open_group(), "");
    assert_eq!(ui.get_active_tool().key, "password");
    ui.set_tool_query("水印".into());
    redraw();
    click(75., 124.);
    assert_eq!(ui.get_active_tool().key, "stamp");
    assert_eq!(ui.get_open_group(), "marks");
    assert_eq!(ui.get_tool_query(), "");
    ui.set_tool_query("解密".into());
    redraw();
    click(161., 81.);
    assert_eq!(ui.get_tool_query(), "");
    assert_eq!(ui.get_open_group(), "marks");
    assert_eq!(ui.get_active_tool().key, "stamp");
    // Keyboard entry must follow the same selection path as a click.
    click(67., 82.);
    ui.set_tool_query("纠偏".into());
    redraw();
    window.dispatch_event(WindowEvent::KeyPressed {
        text: platform::Key::Return.into(),
    });
    window.dispatch_event(WindowEvent::KeyReleased {
        text: platform::Key::Return.into(),
    });
    redraw();
    assert_eq!(ui.get_active_tool().key, "deskew");
    assert_eq!(ui.get_open_group(), "scans");
    assert_eq!(ui.get_tool_query(), "");
    assert_eq!(password.get_mode(), 2);
    assert_eq!(dimensions.get_height_mm(), "345");
    assert_eq!(numbering.get_options().prefix, "AB");
    assert_eq!(numbering.get_options().kind, 6);
    ui.hide().unwrap();
}

#[cfg(feature = "ui-tests")]
mod harness;
#[cfg(feature = "ui-tests")]
use harness::Harness;
#[cfg(feature = "ui-tests")]
mod documents;
#[cfg(feature = "ui-tests")]
mod pages;
#[cfg(feature = "ui-tests")]
#[test]
fn click_pages() {
    Harness::exercise("pages", pages::run);
}

#[cfg(feature = "ui-tests")]
mod structure;
#[cfg(feature = "ui-tests")]
#[test]
fn click_structure() {
    Harness::exercise("structure", structure::run);
}

#[cfg(feature = "ui-tests")]
mod scans;
#[cfg(feature = "ui-tests")]
#[test]
fn click_scans() {
    Harness::exercise("scans", scans::run);
}
#[cfg(feature = "ui-tests")]
#[test]
fn click_text() {
    Harness::exercise("text", documents::text);
}
#[cfg(feature = "ui-tests")]
#[test]
fn click_password() {
    Harness::exercise("password", documents::password);
}
#[cfg(feature = "ui-tests")]
#[test]
fn click_pictures() {
    Harness::exercise("pictures", documents::pictures);
}
#[cfg(feature = "ui-tests")]
#[test]
fn click_numbering() {
    Harness::exercise("numbering", documents::numbering);
}
#[cfg(feature = "ui-tests")]
#[test]
fn click_stamp() {
    Harness::exercise("stamp", documents::stamp);
}
#[cfg(feature = "ui-tests")]
#[test]
fn click_outline() {
    Harness::exercise("outline", documents::outline);
}
#[cfg(feature = "ui-tests")]
#[test]
fn click_watermark() {
    Harness::exercise("watermark", documents::watermark);
}
#[cfg(feature = "ui-tests")]
#[test]
fn click_office() {
    Harness::exercise("office", documents::office);
}
