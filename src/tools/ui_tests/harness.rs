use super::*;
use crate::test_io;
use i_slint_backend_testing::{AccessibleRole, ElementHandle as Element, ElementRoot};
use slint::{
    LogicalPosition,
    platform::{PointerEventButton, WindowEvent},
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

const W: u32 = 1440;
const H: u32 = 1000;
struct Screen(Rc<MinimalSoftwareWindow>, Rc<Cell<u64>>);
impl Platform for Screen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(self.1.get())
    }
}

pub(super) struct Harness {
    pub ui: AppWindow,
    pub pdf: PathBuf,
    pub image: PathBuf,
    dir: tempfile::TempDir,
    screen: Rc<MinimalSoftwareWindow>,
    clock: Rc<Cell<u64>>,
    log: RefCell<fs::File>,
    seen: RefCell<BTreeSet<(String, String)>>,
    clicked: RefCell<BTreeSet<(String, String)>>,
    suite: String,
}

impl Harness {
    pub fn exercise(suite: &str, script: fn(&Self)) {
        test_io::start();
        let screen = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        let clock = Rc::new(Cell::new(1));
        platform::set_platform(Box::new(Screen(screen.clone(), clock.clone()))).unwrap();
        let ui = AppWindow::new().unwrap();
        install(&ui);
        ui.show().unwrap();
        screen.set_size(PhysicalSize::new(W, H));
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("样本.pdf");
        fs::write(&pdf, include_bytes!("../page_tools/testdata/labels.pdf")).unwrap();
        let image = dir.path().join("示例.png");
        image::RgbImage::from_pixel(90, 60, image::Rgb([40, 150, 140]))
            .save(&image)
            .unwrap();
        fs::create_dir_all("target/button-audit").unwrap();
        let log =
            RefCell::new(fs::File::create(format!("target/button-audit/{suite}.tsv")).unwrap());
        let h = Self {
            ui,
            pdf,
            image,
            dir,
            screen,
            clock,
            log,
            seen: RefCell::default(),
            clicked: RefCell::default(),
            suite: suite.into(),
        };
        h.wait();
        h.render(false);
        script(&h);
        h.wait();
        test_io::check();
        let clicked = h.clicked.borrow();
        let checked = h.seen.borrow();
        let missing = checked.difference(&clicked).collect::<Vec<_>>();
        for (key, label) in checked.iter() {
            writeln!(h.log.borrow_mut(), "SEEN\t{key}\t{label}").unwrap();
        }
        for (k, label) in checked.difference(&clicked) {
            writeln!(h.log.borrow_mut(), "UNCOVERED\t{k}\t{label}").unwrap();
        }
        writeln!(h.log.borrow_mut(), "DONE\t{suite}\t{}", clicked.len()).unwrap();
        h.ui.hide().unwrap();
        assert!(missing.is_empty(), "可见但尚未点击的按钮 {missing:?}");
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    pub fn file(&self, p: &Path) {
        self.files(&[p]);
    }
    pub fn files(&self, paths: &[&Path]) {
        test_io::choose(Some(paths.iter().map(|p| p.to_path_buf()).collect()));
    }
    pub fn cancel(&self) {
        test_io::choose(None);
    }
    fn advance(&self) {
        self.clock.set(self.clock.get() + 400);
        platform::update_timers_and_animations();
    }
    pub fn wait(&self) {
        let mut idle = 0;
        for _ in 0..100 {
            self.advance();
            if test_io::pump() {
                idle = 0
            } else {
                idle += 1
            }
            if idle == 3 {
                return;
            }
        }
        panic!("任务循环未完成");
    }
    pub fn render(&self, capture: bool) {
        self.ui.window().request_redraw();
        let mut buf = vec![slint::Rgb8Pixel::default(); (W * H) as usize];
        self.screen.draw_if_needed(|r| {
            r.render(&mut buf, W as usize);
        });
        if capture {
            let img = image::RgbImage::from_fn(W, H, |x, y| {
                let p = buf[(y * W + x) as usize];
                image::Rgb([p.r, p.g, p.b])
            });
            img.save(format!(
                "target/button-audit/{}-{}.png",
                self.suite,
                self.ui.get_active_tool().key
            ))
            .unwrap();
        }
    }
    fn entries(&self) -> Vec<(String, Element)> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        let active = self.ui.get_active_tool().key.to_string();
        self.ui.root_element().visit_descendants::<()>(|e| {
            if matches!(
                e.accessible_role(),
                Some(
                    i_slint_backend_testing::AccessibleRole::Text
                        | i_slint_backend_testing::AccessibleRole::None
                )
            ) {
                return std::ops::ControlFlow::Continue(());
            }
            if let Some(label) = e.accessible_label().filter(|s| !s.is_empty()) {
                let pos = e.absolute_position();
                let size = e.size();
                if size.width > 0.
                    && size.height > 0.
                    && seen.insert((pos.x as i32, pos.y as i32, label.to_string()))
                {
                    if pos.x >= self.ui.get_sidebar_width()
                        && matches!(
                            e.accessible_role(),
                            Some(
                                i_slint_backend_testing::AccessibleRole::Button
                                    | i_slint_backend_testing::AccessibleRole::Checkbox
                            )
                        )
                    {
                        self.seen
                            .borrow_mut()
                            .insert((active.clone(), label.to_string()));
                    }
                    out.push((label.to_string(), e));
                }
            }
            std::ops::ControlFlow::Continue(())
        });
        out
    }
    #[track_caller]
    fn locate(&self, label: &str, n: usize, nav: bool) -> Element {
        self.wait();
        let elements = self.entries();
        let pick = elements
            .iter()
            .filter(|(s, e)| {
                s == label && (e.absolute_position().x < self.ui.get_sidebar_width()) == nav
            })
            .nth(n);
        if let Some((_, e)) = pick {
            if e.accessible_enabled() != Some(false) {
                return e.clone();
            }
        }
        self.render(true);
        let desc = elements
            .iter()
            .map(|(s, e)| {
                format!(
                    "{s} [{:.0},{:.0}]{}",
                    e.absolute_position().x,
                    e.absolute_position().y,
                    if e.accessible_enabled() == Some(false) {
                        "禁用"
                    } else {
                        ""
                    }
                )
            })
            .collect::<Vec<_>>();
        panic!(
            "{} 未找到可点击控件 {label} #{n}，当前控件 {desc:?}",
            self.ui.get_active_tool().key
        );
    }
    pub fn has(&self, label: &str) -> bool {
        self.wait();
        self.entries()
            .iter()
            .any(|(s, e)| s == label && e.absolute_position().x >= self.ui.get_sidebar_width())
    }
    pub fn enabled(&self, label: &str) -> bool {
        self.wait();
        self.entries().iter().any(|(s, e)| {
            s == label
                && e.absolute_position().x >= self.ui.get_sidebar_width()
                && e.accessible_enabled() != Some(false)
        })
    }
    fn point(el: &Element, relative: (f32, f32)) -> (f32, f32) {
        let p = el.absolute_position();
        let size = el.size();
        (
            p.x + relative.0 * size.width,
            p.y + relative.1 * size.height,
        )
    }
    #[track_caller]
    pub fn center(&self, label: &str) -> (f32, f32) {
        Self::point(&self.locate(label, 0, false), (0.5, 0.5))
    }
    #[track_caller]
    pub fn open(&self, key: &str) {
        let group = self
            .ui
            .get_groups()
            .iter()
            .find(|g| g.cards.iter().any(|c| c.key == key))
            .unwrap();
        if self.ui.get_open_group() != group.key {
            self.press(&format!("{}，已收起", group.title), 0, true);
        }
        let card = group.cards.iter().find(|c| c.key == key).unwrap();
        self.press(&card.title, 0, true);
        if self.clicked.borrow().is_empty() {
            self.seen.borrow_mut().clear();
        }
        assert_eq!(self.ui.get_active_tool().key, key);
        self.entries();
    }
    fn controls(&self, role: AccessibleRole) -> Vec<Element> {
        self.wait();
        let mut fields = std::collections::BTreeMap::new();
        self.ui.root_element().visit_descendants::<()>(|item| {
            let p = item.absolute_position();
            if item.accessible_role() == Some(role)
                && p.x >= self.ui.get_sidebar_width()
                && item.accessible_enabled() != Some(false)
                && item.size().width > 0.
            {
                fields.insert((p.y as i32, p.x as i32), item);
            }
            std::ops::ControlFlow::Continue(())
        });
        fields.into_values().collect()
    }
    /// Fluent places the up/down glyphs in two adjacent 32px cells.
    pub fn spins(&self, expected: usize) {
        let controls = || self.controls(AccessibleRole::Spinbox);
        let n = controls().len();
        assert_eq!(
            n,
            expected,
            "{} 的数值框数量",
            self.ui.get_active_tool().key
        );
        for i in 0..n {
            let el = &controls()[i];
            let value = |e: &Element| e.accessible_value().unwrap().parse::<i32>().unwrap();
            let before = value(el);
            let change = if el.accessible_value_maximum() == Some(before as f32) {
                -1
            } else {
                1
            };
            for step in [change, -change] {
                let field = &controls()[i];
                let p = field.absolute_position();
                let size = field.size();
                let x = p.x + size.width - if step > 0 { 48. } else { 16. };
                let y = p.y + size.height / 2.;
                let id = field.accessible_label().unwrap_or_default();
                self.trace(
                    "SPIN",
                    &self.ui.get_active_tool().key,
                    &format!("{id} #{i} {step:+}"),
                    x,
                    y,
                );
                self.at(x, y);
                assert_eq!(
                    value(&controls()[i]),
                    if step == change {
                        before + step
                    } else {
                        before
                    },
                    "{} 数值框 {id} #{i}",
                    self.ui.get_active_tool().key
                );
            }
        }
    }
    pub fn combos(&self) {
        let controls = || self.controls(AccessibleRole::Combobox);
        let count = controls().len();
        assert!(
            count > 0,
            "{} 没有可用下拉框",
            self.ui.get_active_tool().key
        );
        for i in 0..count {
            let field = &controls()[i];
            let p = field.absolute_position();
            let size = field.size();
            let (x, y) = (p.x + size.width - 16., p.y + size.height / 2.);
            let before = field.accessible_value();
            self.trace(
                "COMBO",
                &self.ui.get_active_tool().key,
                &format!("{} #{i}", before.clone().unwrap_or_default()),
                x,
                y,
            );
            self.at(x, y);
            assert_eq!(
                field.accessible_expanded(),
                Some(true),
                "{} 下拉框 {i} 未打开",
                self.ui.get_active_tool().key
            );
            let window = self.ui.window();
            window.dispatch_event(WindowEvent::KeyPressed {
                text: platform::Key::Escape.into(),
            });
            window.dispatch_event(WindowEvent::KeyReleased {
                text: platform::Key::Escape.into(),
            });
            self.wait();
            assert_eq!(field.accessible_expanded(), Some(false));
            assert_eq!(field.accessible_value(), before);
        }
    }
    fn trace(&self, kind: &str, key: &str, label: &str, x: f32, y: f32) {
        writeln!(
            self.log.borrow_mut(),
            "{kind}\t{key}\t{label}\t{x:.0}\t{y:.0}"
        )
        .unwrap();
    }
    #[track_caller]
    pub(super) fn press(&self, label: &str, n: usize, nav: bool) {
        let e = self.locate(label, n, nav);
        let (x, y) = Self::point(&e, (0.5, 0.5));
        let key = self.ui.get_active_tool().key.to_string();
        self.trace(if nav { "NAV" } else { "CLICK" }, &key, label, x, y);
        self.pointer((x, y), (x, y));
        if !nav {
            test_io::check();
            self.clicked.borrow_mut().insert((key, label.to_owned()));
        }
    }
    #[track_caller]
    pub fn nth(&self, label: &str, n: usize) {
        self.press(label, n, false)
    }
    #[track_caller]
    pub fn click(&self, label: &str) {
        self.nth(label, 0)
    }
    pub fn at(&self, x: f32, y: f32) {
        self.drag(x, y, x, y)
    }
    pub fn drag(&self, x: f32, y: f32, x2: f32, y2: f32) {
        self.trace(
            "POINTER",
            &self.ui.get_active_tool().key,
            &format!("to {x2:.0},{y2:.0}"),
            x,
            y,
        );
        self.pointer((x, y), (x2, y2));
    }
    pub fn drag_in(&self, label: &str, start: (f32, f32), end: (f32, f32)) {
        let el = self.locate(label, 0, false);
        let a = Self::point(&el, start);
        let b = Self::point(&el, end);
        self.drag(a.0, a.1, b.0, b.1);
    }
    fn pointer(&self, (x, y): (f32, f32), (u, v): (f32, f32)) {
        assert!(
            (0.0..W as f32).contains(&x) && (0.0..H as f32).contains(&y),
            "目标不在窗口内 {x} {y}"
        );
        let win = self.ui.window();
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        win.dispatch_event(WindowEvent::PointerMoved { position });
        win.dispatch_event(WindowEvent::PointerPressed { position, button });
        if (x, y) != (u, v) {
            for step in 1..=10 {
                let d = step as f32 / 10.;
                win.dispatch_event(WindowEvent::PointerMoved {
                    position: LogicalPosition::new(x + (u - x) * d, y + (v - y) * d),
                });
            }
        }
        win.dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(u, v),
            button,
        });
        self.wait();
    }
}
