#!/usr/bin/env python3
"""Stage the native qpdf engine next to the app (Python 3.9+, no pip packages).

  python scripts/bundle_qpdf.py --profile debug
  cargo test pdf::tests
  python scripts/bundle_qpdf.py --profile release

For an offline build, add --archive PATH to use the same verified official ZIP.
Use --dest DIR for a custom Cargo target/profile or final distribution directory.
Ship the entire engine directory next to the app, not just the executable. On
macOS use Contents/MacOS as --dest; sign the nested code before signing the app.
The Unix ZIPs have relative loader paths: preserve engine/bin, engine/lib and
library symlinks. No runtime download, extraction, PATH or installed qpdf needed.

Linux release builds: upstream uses Ubuntu 22.04. Supply /usr/share/doc and
/usr/share/common-licenses from that build baseline (install libffi8, libgnutls30,
libhogweed6, libidn2-0, libjpeg-turbo8, libnettle8, libp11-kit0, libtasn1-6,
libunistring2). For another build host, use --linux-docs /path/to/usr/share/doc,
with common-licenses in its sibling directory. Distribute corresponding source
as required for the LGPL libraries. Verify the final bundle on each target OS.

Archive hashes: https://github.com/qpdf/qpdf/releases/tag/v12.4.3 . The qpdf
license and notices come from that tag; OpenSSL, jpeg and zlib copyright files
come from its vcpkg.zip. The Windows build uses the upstream MinGW runtime,
including GCC's Runtime Library Exception and the mingw-w64/winpthreads notices.
"""

import argparse
import hashlib
import os
import platform
import shutil
import stat
import sys
import tempfile
import urllib.request
import zipfile
from pathlib import Path, PurePosixPath

VERSION = "12.4.3"
ARCHIVES = {
    ("Windows", "x86_64"): ("mingw64", "a57bcfb65b55586401a53a70a723c5ab831cbfcd88333ed230e401ba10b885fb"),
    ("Darwin", "x86_64"): ("bin-macos-x86_64", "0cb25c87144b084f4b964c032490c89d4af174cd6fde58204194250726f29778"),
    ("Darwin", "arm64"): ("bin-macos-arm64", "037bd95c5ebce1fea87ee4da7e4c03a0fa1dd3aba048965e0fd666280154f7bb"),
    ("Linux", "x86_64"): ("bin-linux-x86_64", "03de273657212297dd27d1c7d827e30b181a96dac7f0ce8466f20b38455c1781"),
    ("Linux", "arm64"): ("bin-linux-aarch64", "6141a6ab3e94f48de878748981c3a14601f56d504fca972fea642dc17595d67d"),
}
LINUX_PACKAGES = (
    "libffi8", "libgnutls30", "libhogweed6", "libidn2-0", "libjpeg-turbo8",
    "libnettle8", "libp11-kit0", "libtasn1-6", "libunistring2",
)
HERE = Path(__file__).resolve().parent


def verify_file(archive, expected):
    digest = hashlib.sha256()
    with archive.open("rb") as src:
        for block in iter(lambda: src.read(1024 * 1024), b""):
            digest.update(block)
    if digest.hexdigest() != expected:
        raise ValueError(f"SHA-256 mismatch for {archive}: expected {expected}, got {digest.hexdigest()}")


def stage_runtime(archive, engine, stem, windows):
    with zipfile.ZipFile(archive) as z:
        for member in z.infolist():
            if member.is_dir():
                continue
            path = PurePosixPath(member.filename)
            if windows:
                if path.parent != PurePosixPath(stem, "bin"):
                    continue
                if path.name != "qpdf.exe" and path.suffix.lower() != ".dll":
                    continue
                path = PurePosixPath("bin", path.name)
            elif path != PurePosixPath("bin/qpdf") and path.parent != PurePosixPath("lib"):
                continue
            target = engine.joinpath(*path.parts)
            target.parent.mkdir(parents=True, exist_ok=True)
            if stat.S_ISLNK(member.external_attr >> 16):
                target.symlink_to(z.read(member).decode("ascii"))
            else:
                with z.open(member) as src, target.open("wb") as dst:
                    shutil.copyfileobj(src, dst)
                if not windows:
                    target.chmod(0o755)


def stage_notices(engine, system, linux_docs):
    dest = engine / "licenses"
    dest.mkdir()
    notices = ["qpdf.txt", "jpeg.txt"]
    if system in ("Windows", "Darwin"):
        notices.append("openssl.txt")
    if system == "Windows":
        notices.extend(["zlib.txt", "windows-runtime.txt"])
    for name in notices:
        shutil.copyfile(HERE / "qpdf-licenses" / name, dest / name)
    if system == "Linux":
        for package in LINUX_PACKAGES:
            shutil.copyfile(linux_docs / package / "copyright", dest / (package + ".txt"))
        shutil.copytree(linux_docs.parent / "common-licenses", dest / "common-licenses")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--profile", choices=("debug", "release"), default="debug")
    parser.add_argument("--dest", type=Path, help="Directory containing the app executable")
    parser.add_argument("--archive", type=Path, help="Offline copy of the pinned release ZIP")
    parser.add_argument("--linux-docs", type=Path, default=Path("/usr/share/doc"))
    args = parser.parse_args()
    system = platform.system()
    arch = platform.machine().lower()
    arch = {"amd64": "x86_64", "aarch64": "arm64"}.get(arch, arch)
    if (system, arch) not in ARCHIVES:
        parser.error(f"no pinned build for {system} {arch}")
    kind, digest = ARCHIVES[system, arch]
    stem = f"qpdf-{VERSION}-{kind}"
    url = f"https://github.com/qpdf/qpdf/releases/download/v{VERSION}/{stem}.zip"
    dest = args.dest or Path(os.environ.get("CARGO_TARGET_DIR", HERE.parent / "target")) / args.profile
    dest.mkdir(parents=True, exist_ok=True)
    installed = dest / "engine"
    manifest = "qpdf-bundle.txt"
    if installed.exists() and not (installed / manifest).is_file():
        parser.error(f"refusing to replace unmanaged directory {installed}")
    with tempfile.TemporaryDirectory(dir=dest) as tmpdir:
        tmp = Path(tmpdir)
        archive = args.archive
        if archive is None:
            archive = tmp / (stem + ".zip")
            print(f"Downloading {url}", flush=True)
            with urllib.request.urlopen(url, timeout=90) as src, archive.open("wb") as dst:
                shutil.copyfileobj(src, dst)
        verify_file(archive, digest)
        staged = tmp / "engine"
        stage_runtime(archive, staged, stem, system == "Windows")
        stage_notices(staged, system, args.linux_docs)
        (staged / manifest).write_text(f"{url}\nSHA-256: {digest}\n", encoding="utf-8")
        previous = tmp / "previous"
        if installed.exists():
            installed.rename(previous)
        try:
            staged.rename(installed)
        except OSError:
            if previous.exists():
                previous.rename(installed)
            raise
    print(f"Installed {stem} in {installed}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        sys.exit(str(error))
