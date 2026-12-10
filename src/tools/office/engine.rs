use std::{ffi::OsStr, fs::{self, File}, io::{ErrorKind, Read}, path::Path};
use tempfile::{Builder, TempPath};

#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Availability {
    pub word: bool,
    pub powerpoint: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind { Word, PowerPoint }

impl Kind {
    pub fn from_path(path: &Path) -> Result<Self, String> {
        let is = |names: &[&str], ext: &OsStr| names.iter().any(|name| ext.eq_ignore_ascii_case(name));
        match path.extension() {
            Some(ext) if is(&["doc", "docx"], ext) => Ok(Self::Word),
            Some(ext) if is(&["ppt", "pptx"], ext) => Ok(Self::PowerPoint),
            _ => Err("只支持 DOC、DOCX、PPT 和 PPTX 文件".into()),
        }
    }

    pub fn supported(self, available: Availability) -> bool {
        match self { Self::Word => available.word, Self::PowerPoint => available.powerpoint }
    }
}

/// Office stops at a password box that nobody is here to answer. A DOCX or PPTX with
/// a password to open is no longer a ZIP but an OLE container, which shows without
/// opening the file. A protected DOC or PPT keeps its container and is caught later.
fn needs_password(source: &Path) -> bool {
    const OLE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    let modern = source.extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("docx") || ext.eq_ignore_ascii_case("pptx")
    });
    let mut header = [0u8; 8];
    let read = File::open(source).and_then(|mut file| file.read_exact(&mut header));
    modern && matches!(read, Ok(()) if header == OLE)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod platform {
    use super::*;
    pub(super) fn detect() -> Result<Availability, String> { Ok(Availability::default()) }
    pub(super) fn export(_: Kind, _: &Path, _: &Path) -> Result<(), String> {
        Err("此系统没有受支持的 Microsoft Office 桌面版".into())
    }
}

pub(super) fn detect() -> Result<Availability, String> { platform::detect() }

pub(super) fn convert(source: &Path, output: &Path, available: Availability) -> Result<(), String> {
    let kind = Kind::from_path(source)?;
    if !kind.supported(available) {
        return Err(match kind {
            Kind::Word => "未检测到 Microsoft Word，不能转换此文件",
            Kind::PowerPoint => "未检测到 Microsoft PowerPoint，不能转换此文件",
        }.into());
    }
    if needs_password(source) {
        return Err("文件已设置打开密码，请先在 Office 中另存为无密码的副本".into());
    }
    match fs::symlink_metadata(output) {
        Ok(_) => return Err(format!("文件已存在，不会覆盖：{}", output.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(format!("无法检查输出位置：{e}")),
    }

    // Office can reuse an open document by path. Give it a private copy under a
    // unique name, so closing the conversion never touches the user's original.
    let mut scratch = Builder::new();
    scratch.prefix("office-pdf-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        scratch.permissions(fs::Permissions::from_mode(0o700));
    }
    let input_dir = scratch.tempdir().map_err(|e| format!("无法创建临时目录：{e}"))?;
    let input = input_dir.path().join(input_dir.path().file_name().ok_or("无法取得临时目录名")?)
        .with_extension(source.extension().ok_or("无法取得源文件的扩展名")?);
    fs::copy(source, &input).map_err(|e| format!("无法复制源文件：{e}"))?;

    let folder = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let folder = std::path::absolute(folder).map_err(|e| format!("无法定位输出目录：{e}"))?;
    let stage = scratch.tempdir_in(folder).map_err(|e| format!("无法在输出目录创建临时文件：{e}"))?;
    let result = stage.path().join("export.pdf");
    platform::export(kind, &input, &result)?;
    let mut header = [0u8; 5];
    File::open(&result).and_then(|mut pdf| pdf.read_exact(&mut header)).map_err(|e| format!("Office 没有生成完整的 PDF：{e}"))?;
    if &header != b"%PDF-" { return Err("Office 生成的文件不是 PDF".into()); }
    TempPath::try_from_path(result).map_err(|e| e.to_string())?.persist_noclobber(output)
        .map_err(|e| format!("无法另存 PDF（不会覆盖已有文件）：{}", e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERYTHING: Availability = Availability { word: true, powerpoint: true };

    #[test]
    fn only_installed_components_unlock_their_format() {
        for word in [false, true] {
            for powerpoint in [false, true] {
                let apps = Availability { word, powerpoint };
                for (name, enabled) in [("report.DOCX", word), ("old.DOC", word), ("slides.PPTX", powerpoint), ("deck.ppt", powerpoint)] {
                    let path = Path::new(name);
                    assert_eq!(Kind::from_path(path).unwrap().supported(apps), enabled);
                    if !enabled {
                        let error = convert(path, Path::new("never.pdf"), apps).unwrap_err();
                        assert!(error.starts_with("未检测到"), "{error}");
                    }
                }
                for unsupported in ["sheet.xlsx", "macro.docm", "slides.pptm", "file.docx.exe", "file"] {
                    assert!(Kind::from_path(Path::new(unsupported)).is_err(), "{unsupported}");
                }
            }
        }
    }

    #[test]
    fn password_protected_office_files_are_refused_before_office_opens_them() {
        let dir = tempfile::tempdir().unwrap();
        const OLE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        for (name, bytes) in [
            ("locked.docx", OLE.as_slice()), ("locked.pptx", OLE.as_slice()),
            ("plain.docx", b"PK\x03\x04".as_slice()), ("plain.pptx", b"PK\x03\x04".as_slice()),
            ("old.doc", OLE.as_slice()), ("old.ppt", OLE.as_slice()), ("broken.docx", b"PK".as_slice()),
        ] {
            fs::write(dir.path().join(name), bytes).unwrap();
        }
        for name in ["locked.docx", "locked.pptx"] {
            let error = convert(&dir.path().join(name), &dir.path().join("out.pdf"), EVERYTHING).unwrap_err();
            assert!(error.contains("密码"), "{error}");
        }
        assert!(!dir.path().join("out.pdf").exists());
        for name in ["plain.docx", "plain.pptx", "old.doc", "old.ppt", "broken.docx"] {
            assert!(!needs_password(&dir.path().join(name)), "{name}");
        }
    }

    #[test]
    fn overlapping_names_never_replace_an_existing_output() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("sample.pdf");
        fs::write(&target, b"existing").unwrap();
        for source in ["sample.docx", "sample.pptx"] {
            let error = convert(&dir.path().join(source), &target, EVERYTHING).unwrap_err();
            assert!(error.contains("已存在"), "{error}");
        }
        assert_eq!(fs::read(&target).unwrap(), b"existing");
    }
}
