#!/usr/bin/env python3
"""Stage a pinned native PDFium library and notices. No Python runtime is shipped.

Run alongside bundle_qpdf.py with the same --profile or --dest. For offline
packaging pass the matching pypdfium2 wheel with --archive. Sources and build
recipes: https://github.com/pypdfium2-team/pypdfium2 and https://pdfium.googlesource.com/pdfium/ .
The macOS binaries target 13+, Linux binaries target glibc 2.17+.
"""
import argparse
import json
import os
import platform
import shutil
import sys
import tempfile
import urllib.request
import zipfile
from pathlib import Path

from bundle_qpdf import verify_file

VERSION = '5.15.2'
BUILDS = {
    ('Windows', 'x86_64'): ('win_amd64', '74d1bace34fb01c660d0b64344d5a4b7d276942b7c6623c88ab59ea21c5acfbd'),
    ('Darwin', 'arm64'): ('macosx_13_0_arm64', 'e71fe832e94421ac3c28d6a6ed4a9e61f22417089652d339f391c4ffc2a44c35'),
    ('Darwin', 'x86_64'): ('macosx_13_0_x86_64', '7f296a298074d76fb7c3d1ecb80d7097a96778bf0ad9c5c48a0170e56e2c6821'),
    ('Linux', 'arm64'): ('manylinux_2_17_aarch64.manylinux2014_aarch64', 'dd46e93c0c3a73f6cea8489baff6d77a5d0759dd53fbbce0aeb49c91830176fc'),
    ('Linux', 'x86_64'): ('manylinux_2_17_x86_64.manylinux2014_x86_64', 'dc31aea5b0fb9fefc9b537a65f4113980b2c40798445736a7e6565bc85161e37'),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--profile', choices=('debug', 'release'), default='debug')
    parser.add_argument('--dest', type=Path)
    parser.add_argument('--archive', type=Path)
    args = parser.parse_args()
    system = platform.system()
    machine = platform.machine().lower()
    arch = {'amd64': 'x86_64', 'aarch64': 'arm64'}.get(machine, machine)
    if (system, arch) not in BUILDS:
        parser.error(f'no pinned PDFium for {system} {arch}')
    tag, digest = BUILDS[system, arch]
    filename = f'pypdfium2-{VERSION}-py3-none-{tag}.whl'
    basename = {'Windows': 'pdfium.dll', 'Darwin': 'libpdfium.dylib', 'Linux': 'libpdfium.so'}[system]
    dest = args.dest or Path(os.environ.get('CARGO_TARGET_DIR', Path(__file__).resolve().parents[1] / 'target')) / args.profile
    dest.mkdir(parents=True, exist_ok=True)
    installed = dest / 'renderer'
    if installed.exists() and not (installed / 'pdfium-bundle.txt').is_file():
        parser.error(f'refusing to replace unmanaged directory {installed}')
    with tempfile.TemporaryDirectory(dir=dest) as temp:
        tmp = Path(temp)
        wheel = args.archive
        if wheel is None:
            with urllib.request.urlopen(f'https://pypi.org/pypi/pypdfium2/{VERSION}/json', timeout=30) as src:
                url = next(x['url'] for x in json.load(src)['urls'] if x['filename'] == filename)
            wheel = tmp / filename
            with urllib.request.urlopen(url, timeout=90) as src, wheel.open('wb') as dst:
                shutil.copyfileobj(src, dst)
        verify_file(wheel, digest)
        staged = tmp / 'renderer'
        staged.mkdir()
        with zipfile.ZipFile(wheel) as archive:
            with archive.open('pypdfium2_raw/' + basename) as src, (staged / basename).open('wb') as dst:
                shutil.copyfileobj(src, dst)
            prefix = f'pypdfium2-{VERSION}.dist-info/licenses/'
            for member in archive.namelist():
                if member.startswith(prefix) and not member.endswith('/'):
                    out = staged / 'licenses' / member[len(prefix):]
                    out.parent.mkdir(parents=True, exist_ok=True)
                    out.write_bytes(archive.read(member))
            (staged / 'pdfium-version.json').write_bytes(archive.read('pypdfium2_raw/version.json'))
        (staged / 'pdfium-bundle.txt').write_text(f'{filename}\nSHA-256: {digest}\n', encoding='utf-8')
        previous = tmp / 'previous'
        if installed.exists():
            installed.rename(previous)
        try:
            staged.rename(installed)
        except OSError:
            if previous.exists():
                previous.rename(installed)
            raise
    print(f'Installed PDFium in {installed}')


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        sys.exit(str(error))
