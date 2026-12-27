//! Test-only OS boundaries. There is no fallback to a real picker, file or clipboard.
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::VecDeque,
    path::{Path, PathBuf},
};

thread_local! {
    static ACTIVE:Cell<bool>=const{Cell::new(false)};
    static QUEUE: RefCell<VecDeque<Box<dyn FnOnce()>>>=const{RefCell::new(VecDeque::new())};
    static CHOICES: RefCell<VecDeque<Option<Vec<PathBuf>>>> = const{RefCell::new(VecDeque::new())};
    static REQUESTS:RefCell<Vec<&'static str>>=const{RefCell::new(Vec::new())};
}
pub fn driving() -> bool {
    ACTIVE.get()
}
pub fn start() {
    ACTIVE.set(true);
}
pub fn enqueue(f: impl FnOnce() + 'static) {
    QUEUE.with_borrow_mut(|q| q.push_back(Box::new(f)));
}
pub fn pump() -> bool {
    let next = QUEUE.with_borrow_mut(|q| q.pop_front());
    if let Some(f) = next {
        f();
        true
    } else {
        false
    }
}
pub fn choose(next: Option<Vec<PathBuf>>) {
    CHOICES.with_borrow_mut(|q| q.push_back(next))
}
pub fn check() {
    assert!(CHOICES.with_borrow(|q| q.is_empty()), "文件对话框未触发");
    let unexpected = REQUESTS.take();
    assert!(unexpected.is_empty(), "未预期的对话框 {unexpected:?}");
}

pub struct FileDialog;
impl FileDialog {
    pub fn new() -> Self {
        Self
    }
    pub fn set_title(self, _: impl Into<String>) -> Self {
        self
    }
    pub fn set_directory(self, _: impl AsRef<Path>) -> Self {
        self
    }
    pub fn set_file_name(self, _: impl Into<String>) -> Self {
        self
    }
    pub fn add_filter(self, _: impl Into<String>, _: &[impl ToString]) -> Self {
        self
    }
    fn consume(self, kind: &'static str) -> Option<Vec<PathBuf>> {
        CHOICES
            .with_borrow_mut(|q| q.pop_front())
            .unwrap_or_else(|| {
                REQUESTS.with_borrow_mut(|r| r.push(kind));
                None
            })
    }
    pub fn pick_file(self) -> Option<PathBuf> {
        self.consume("pick_file")?.into_iter().next()
    }
    pub fn pick_folder(self) -> Option<PathBuf> {
        self.consume("pick_folder")?.into_iter().next()
    }
    pub fn save_file(self) -> Option<PathBuf> {
        self.consume("save_file")?.into_iter().next()
    }
    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        self.consume("pick_files")
    }
}

pub struct ImageData<'a> {
    pub width: usize,
    pub height: usize,
    pub bytes: Cow<'a, [u8]>,
}
pub struct Clipboard;
impl Clipboard {
    pub fn new() -> Result<Self, String> {
        Ok(Self)
    }
    pub fn set_text(&mut self, text: String) -> Result<(), String> {
        if text.is_empty() {
            return Err("未复制文字".into());
        }
        Ok(())
    }
    pub fn set_image(&mut self, data: ImageData<'_>) -> Result<(), String> {
        if data.width == 0 || data.height == 0 || data.bytes.len() != data.width * data.height * 4 {
            return Err("未复制有效像素".into());
        }
        Ok(())
    }
}
