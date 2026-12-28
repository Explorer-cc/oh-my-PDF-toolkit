//! On-demand Windows engines. Nothing in this module runs at window startup.
use lzma_rust2::XzReader;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Mutex,
};

struct Entry {
    path: &'static str,
    size: u64,
    digest: [u8; 32],
}

struct Bundle {
    key: &'static str,
    data: &'static [u8],
    entries: &'static [Entry],
    ready: Mutex<Option<Installed>>,
}

// Keep verified code open without write/delete sharing until the process exits.
struct Installed {
    dir: PathBuf,
    _code: Vec<File>,
}

include!(concat!(env!("OUT_DIR"), "/engines.rs"));

pub(super) fn engine_dir(folder: &str) -> Result<PathBuf, String> {
    let bundle = match folder {
        "engine" => &ENGINE,
        "renderer" => &RENDERER,
        "ghostscript" => &GHOSTSCRIPT,
        _ => return Err(format!("未知 PDF 引擎：{folder}")),
    };
    let mut slot = bundle.ready.lock().map_err(|_| "引擎缓存不可用")?;
    if let Some(ready) = slot.as_ref() {
        return Ok(ready.dir.clone());
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("无法确定当前用户的本地缓存目录。")?
        .join("oh-my-pdf-toolkit")
        .join("engines");
    let ready = bundle.install(&base).map_err(|e| {
        format!(
            "无法准备 {folder}，请检查缓存目录 {} 的权限和可用空间：{e}",
            base.display()
        )
    })?;
    let path = ready.dir.clone();
    *slot = Some(ready);
    Ok(path)
}

fn directory(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    let meta = path.symlink_metadata()?;
    // Never extract through a junction or symlink in the engine tree.
    if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("引擎缓存目录无效"));
    }
    Ok(())
}

impl Entry {
    fn is_code(&self) -> bool {
        self.path.ends_with(".dll") || self.path.ends_with(".exe")
    }

    fn verify(&self, path: &Path) -> io::Result<File> {
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || meta.file_attributes() & 0x400 != 0 || meta.len() != self.size {
            return Err(io::Error::other("引擎文件类型或大小无效"));
        }
        let mut file = OpenOptions::new().read(true).share_mode(1).open(path)?;
        let mut hash = Sha256::new();
        let mut buf = [0; 32 * 1024];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        if hash.finalize()[..] != self.digest {
            return Err(io::Error::other(format!("{} 校验失败", self.path)));
        }
        Ok(file)
    }
}

impl Bundle {
    fn verify(&self, dir: &Path) -> io::Result<Installed> {
        let mut code = vec![];
        for entry in self.entries {
            let path = dir.join(entry.path);
            let file = entry.verify(&path)?;
            if entry.is_code() {
                code.push(file);
            }
        }
        Ok(Installed {
            dir: dir.to_owned(),
            _code: code,
        })
    }

    fn extract(&self, dest: &Path) -> io::Result<()> {
        let mut stream = XzReader::new(self.data, false);
        for entry in self.entries {
            let path = dest.join(entry.path);
            directory(path.parent().unwrap())?;
            let mut out = File::create_new(&path)?;
            let mut source = (&mut stream).take(entry.size);
            if io::copy(&mut source, &mut out)? != entry.size {
                return Err(io::Error::other("内嵌引擎数据不完整"));
            }
        }
        if stream.read(&mut [0])? != 0 {
            return Err(io::Error::other("内嵌引擎数据长度不正确"));
        }
        Ok(())
    }

    fn install(&self, base: &Path) -> io::Result<Installed> {
        directory(base)?;
        // Only one instance checks or publishes this engine at a time.
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(base.join(format!("{}.lock", self.key)))?;
        lock.lock()?;
        let dir = base.join(self.key);
        if dir.try_exists()? {
            directory(&dir)?;
            if let Ok(ready) = self.verify(&dir) {
                return Ok(ready);
            }
        }

        // Windows may deny replacing an individual DLL. Prepare an entire,
        // verified engine alongside the old cache before switching directories.
        let stage = tempfile::tempdir_in(base)?;
        let fresh = stage.path().join("new");
        self.extract(&fresh)
            .map_err(|e| io::Error::other(format!("解压失败：{e}")))?;
        drop(self.verify(&fresh)?);
        if dir.try_exists()? {
            fs::rename(&dir, stage.path().join("old"))
                .map_err(|e| io::Error::other(format!("无法移开损坏的引擎目录：{e}")))?;
        }
        fs::rename(&fresh, &dir).map_err(|e| io::Error::other(format!("无法启用引擎：{e}")))?;
        self.verify(&dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_reuses_files_repairs_damage_and_extracts_only_requested_engine() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("引擎 缓存");
        let dir = RENDERER.install(&base).unwrap().dir;
        let dll = dir.join("pdfium.dll");
        assert!(dll.exists() && dir.join("LICENSE").exists());
        assert!(!base.join(ENGINE.key).exists());
        assert!(!base.join(GHOSTSCRIPT.key).exists());
        let original = fs::read(&dll).unwrap();
        let same = same_file::Handle::from_path(&dll).unwrap();
        drop(RENDERER.install(&base).unwrap());
        assert_eq!(same, same_file::Handle::from_path(&dll).unwrap());
        drop(same);
        let mut damaged = original.clone();
        damaged[0] ^= 1;
        fs::write(&dll, damaged).unwrap();
        fs::remove_file(dir.join("LICENSE")).unwrap();
        drop(RENDERER.install(&base).unwrap());
        assert_eq!(fs::read(dll).unwrap(), original);
        assert!(dir.join("LICENSE").exists());
    }

    #[test]
    fn concurrent_instances_share_complete_engine() {
        let temp = tempfile::tempdir().unwrap();
        let installs = std::thread::scope(|s| {
            let first = s.spawn(|| ENGINE.install(temp.path()).unwrap());
            let second = ENGINE.install(temp.path()).unwrap();
            (first.join().unwrap(), second)
        });
        assert_eq!(installs.0.dir, installs.1.dir);
        assert!(installs.0.dir.join("bin/qpdf.exe").is_file());
        assert_eq!(installs.0._code.len(), 5);
        assert_eq!(installs.1._code.len(), 5);
    }
}
