#!/usr/bin/env python3
"""Stage Ghostscript alongside the app (Python 3.9+, no pip packages).

  python scripts/bundle_ghostscript.py --profile debug
  python scripts/bundle_ghostscript.py --profile release

Use --dest DIR for a custom distribution directory (Contents/MacOS on macOS).
For offline packaging pass --archive gs10081w64.exe on Windows x64 (7-Zip on
PATH) or --archive ghostscript-10.08.1.tar.xz on Unix (native C/C++ toolchain,
GNU make and standard Unix build utilities). No system installation is made.

Ship the entire ghostscript directory. Provide complete corresponding source
and build scripts alongside releases under the GNU AGPL v3; upstream URLs in
the manifest identify the source but do not replace distribution obligations.
Release assets and SHA-256: https://github.com/ArtifexSoftware/ghostpdl-downloads/releases/tag/gs10081
"""

import argparse
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

from bundle_qpdf import verify_file

VERSION = "10.08.1"
RELEASE = "https://github.com/ArtifexSoftware/ghostpdl-downloads/releases/download/gs10081"
SOURCE = f"ghostscript-{VERSION}.tar.xz"
SOURCE_SHA256 = "d0fd005b1c4bdefdc7f4810c944854475579cd0d64dfdb4aca45203d8744eca8"
WINDOWS = "gs10081w64.exe"
WINDOWS_SHA256 = "e661bfbbbbbd3935a5b6f26dd5e5856e3b1434288178a1132be1cdd5fc28adb8"
HERE = Path(__file__).resolve().parent


def stage_windows(archive, staged):
    seven_zip = shutil.which("7z") or shutil.which("7zz")
    if not seven_zip:
        raise ValueError("7-Zip (7z or 7zz) is required on PATH for Windows packaging")
    # Read only the console launcher, its DLL (including the ROM filesystem)
    # and license. Never execute the NSIS installer or install registry keys.
    subprocess.run([seven_zip, "x", "-bso0", f"-o{staged}", str(archive.resolve()),
                    "bin/gswin64c.exe", "bin/gsdll64.dll", "doc/COPYING"], check=True)
    (staged / "doc").rename(staged / "licenses")
    return staged / "bin" / "gswin64c.exe"


def stage_unix(archive, staged):
    # Use a separate build tree: upstream makefiles require paths without spaces.
    with tempfile.TemporaryDirectory() as build:
        with tarfile.open(archive, "r:xz") as source:
            # Only the pinned, verified Artifex source is ever unpacked here.
            source.extractall(build)
        root = Path(build) / f"ghostscript-{VERSION}"
        subprocess.run([
            "./configure", "--enable-compile-inits", "--disable-dynamic", "--without-x",
            "--disable-gtk", "--disable-cups", "--disable-dbus", "--disable-fontconfig",
            "--without-libidn", "--without-libpaper", "--without-tesseract", "--without-ijs",
            "--disable-contrib", "--with-drivers=pdfwrite",
        ], cwd=root, check=True)
        subprocess.run(["make", f"-j{os.cpu_count() or 1}"], cwd=root, check=True)
        (staged / "bin").mkdir(parents=True)
        (staged / "licenses").mkdir()
        shutil.copy2(root / "bin" / "gs", staged / "bin")
        shutil.copyfile(root / "doc" / "COPYING", staged / "licenses" / "COPYING")
    return staged / "bin" / "gs"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--profile", choices=("debug", "release"), default="debug")
    parser.add_argument("--dest", type=Path, help="Directory containing the app executable")
    parser.add_argument("--archive", type=Path, help="Offline copy of the pinned release asset")
    args = parser.parse_args()
    system = platform.system()
    windows = system == "Windows"
    if windows and platform.machine().lower() in ("amd64", "x86_64"):
        filename, digest = WINDOWS, WINDOWS_SHA256
    elif system in ("Linux", "Darwin"):
        filename, digest = SOURCE, SOURCE_SHA256
    else:
        parser.error(f"unsupported Ghostscript target: {system} {platform.machine()}")
    dest = args.dest or Path(os.environ.get("CARGO_TARGET_DIR", HERE.parent / "target")) / args.profile
    dest.mkdir(parents=True, exist_ok=True)
    installed = dest / "ghostscript"
    manifest = "ghostscript-bundle.txt"
    if installed.exists() and not (installed / manifest).is_file():
        parser.error(f"refusing to replace unmanaged directory {installed}")
    with tempfile.TemporaryDirectory(dir=dest) as tmpdir:
        tmp = Path(tmpdir)
        archive = args.archive
        url = f"{RELEASE}/{filename}"
        if archive is None:
            archive = tmp / filename
            print(f"Downloading {url}", flush=True)
            with urllib.request.urlopen(url, timeout=90) as src, archive.open("wb") as dst:
                shutil.copyfileobj(src, dst)
        verify_file(archive, digest)
        staged = tmp / "ghostscript"
        gs = stage_windows(archive, staged) if windows else stage_unix(archive, staged)
        help_text = subprocess.check_output([gs, "-h"])
        if b"pdfwrite" not in help_text.split() or b"%rom%Resource/Init/" not in help_text:
            raise ValueError("Ghostscript must include pdfwrite and compiled initialization resources")
        shutil.copyfile(HERE / "ghostscript-notices.txt", staged / "licenses" / "third-party.txt")
        (staged / manifest).write_text(
            f"GPL Ghostscript {VERSION} (GNU AGPL v3, see licenses/COPYING)\n"
            f"Archive: {url}\nSHA-256: {digest}\n"
            f"Corresponding source: {RELEASE}/{SOURCE}\nSHA-256: {SOURCE_SHA256}\n"
            "Packaging recipe: scripts/bundle_ghostscript.py\n", encoding="utf-8")
        previous = tmp / "previous"
        if installed.exists():
            installed.rename(previous)
        try:
            staged.rename(installed)
        except OSError:
            if previous.exists():
                previous.rename(installed)
            raise
    print(f"Installed Ghostscript {VERSION} in {installed}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, tarfile.TarError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
