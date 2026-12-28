"""Build independent XZ streams from the pinned Windows x64 engine bundles."""

import hashlib
import json
import lzma
import sys
from pathlib import Path


# Only these files can be loaded as code. Never package the entire Cargo directory.
FILES = {
    "engine": (
        "bin/qpdf.exe", "bin/qpdf30.dll", "bin/libgcc_s_seh-1.dll",
        "bin/libstdc++-6.dll", "bin/libwinpthread-1.dll", "qpdf-bundle.txt",
    ),
    "renderer": ("pdfium.dll", "pdfium-version.json", "pdfium-bundle.txt"),
    "ghostscript": ("bin/gswin64c.exe", "bin/gsdll64.dll", "ghostscript-bundle.txt"),
}


def bundle(root, out, name, required):
    source = root / name
    notices = sorted(p.relative_to(source).as_posix()
                     for p in (source / "licenses").rglob("*") if p.is_file())
    if not notices:
        raise ValueError(f"Missing {source / 'licenses'}")
    paths = [(rel, source / rel) for rel in [*required, *notices]]
    paths.append(("LICENSE", Path(__file__).resolve().parents[1] / "LICENSE"))
    entries = []
    archive = out / f"{name}.xz"
    with lzma.open(archive, "wb", format=lzma.FORMAT_XZ, preset=6) as stream:
        for rel, path in paths:
            if not rel.isascii() or path.is_symlink() or not path.is_file():
                raise ValueError(f"Invalid bundle file: {path}")
            digest = hashlib.sha256()
            size = 0
            with path.open("rb") as f:
                for block in iter(lambda: f.read(1024 * 1024), b""):
                    digest.update(block)
                    stream.write(block)
                    size += len(block)
            entries.append(f"Entry {{ path: {json.dumps(rel)}, size: {size}, "
                           f"digest: {list(digest.digest())} }}")
    # Bind paths, file boundaries and contents to one immutable cache directory.
    manifest = ",\n".join(entries)
    key = hashlib.sha256(manifest.encode("ascii")).hexdigest()[:32]
    return f'''static {name.upper()}: Bundle = Bundle {{
        key: "{name}-{key}",
        data: include_bytes!("{name}.xz"),
        entries: &[{manifest}],
        ready: std::sync::Mutex::new(None),
    }};
    '''


def main():
    root, out = map(Path, sys.argv[1:])
    definitions = [bundle(root, out, name, paths) for name, paths in FILES.items()]
    (out / "engines.rs").write_text("\n".join(definitions), encoding="utf-8")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, lzma.LZMAError) as e:
        sys.exit(str(e))
