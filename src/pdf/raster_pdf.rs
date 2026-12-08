use std::{
    fs,
    io::{self, BufWriter, Seek, Write},
    path::Path,
};

use flate2::{Compression, write::ZlibEncoder};
use image::RgbImage;
use tempfile::NamedTempFile;

/// Write one RGB bitmap per page. Page dimensions are in PDF points (1/72 inch).
/// The destination is replaced only after all pages and the cross-reference table are written.
/// Callers are responsible for confirming replacements and protecting input paths.
pub(crate) fn write_pages(
    output: &Path,
    count: usize,
    page: impl FnMut(usize) -> Result<(RgbImage, f32, f32), String>,
) -> Result<(), String> {
    if count == 0 {
        return Err("不能保存没有页面的 PDF".into());
    }
    let replace = match fs::symlink_metadata(output) {
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(format!("无法检查输出文件 {}：{e}", output.display())),
    };
    let dir = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut staged = NamedTempFile::new_in(dir)
        .map_err(|e| format!("无法在 {} 创建临时文件：{e}", dir.display()))?;
    write_document(staged.as_file_mut(), count, page)
        .map_err(|e| format!("无法生成 PDF：{e}"))?;
    let saved = if replace { staged.persist(output) } else { staged.persist_noclobber(output) };
    saved.map(drop).map_err(|e| format!("无法保存 {}：{}", output.display(), e.error))
}

// Each page has four consecutive objects: page, contents, image and compressed image length.
// An indirect length lets us compress straight to disk without a second bitmap-sized buffer.
fn page_id(index: usize) -> usize {
    3 + index * 4
}

fn begin_object<W: Write + Seek>(out: &mut W, offsets: &mut Vec<u64>) -> io::Result<()> {
    let offset = out.stream_position()?;
    if offset > 9_999_999_999 {
        return Err(io::Error::other("输出超出 PDF 交叉引用表的大小限制"));
    }
    offsets.push(offset);
    writeln!(out, "{} 0 obj", offsets.len())
}

fn write_document(
    file: &mut fs::File,
    count: usize,
    mut page: impl FnMut(usize) -> Result<(RgbImage, f32, f32), String>,
) -> io::Result<()> {
    let mut out = BufWriter::new(file);
    let mut offsets = Vec::new();
    out.write_all(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")?;
    begin_object(&mut out, &mut offsets)?;
    writeln!(out, "<< /Type /Catalog /Pages 2 0 R >>\nendobj")?;
    begin_object(&mut out, &mut offsets)?;
    write!(out, "<< /Type /Pages /Count {count} /Kids [")?;
    for i in 0..count {
        write!(out, " {} 0 R", page_id(i))?;
    }
    writeln!(out, " ] >>\nendobj")?;

    for i in 0..count {
        let (image, w, h) = page(i).map_err(io::Error::other)?;
        if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0
            || image.width() == 0 || image.height() == 0
        {
            return Err(io::Error::other(format!("第 {} 页的尺寸无效", i + 1)));
        }
        let id = page_id(i);
        begin_object(&mut out, &mut offsets)?;
        writeln!(out, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << /XObject << /Im {} 0 R >> >> /Contents {} 0 R >>\nendobj", id + 2, id + 1)?;
        begin_object(&mut out, &mut offsets)?;
        let draw = format!("q\n{w} 0 0 {h} 0 0 cm\n/Im Do\nQ");
        writeln!(out, "<< /Length {} >>\nstream\n{draw}\nendstream\nendobj", draw.len())?;
        begin_object(&mut out, &mut offsets)?;
        writeln!(out, "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} 0 R >>\nstream", image.width(), image.height(), id + 3)?;
        let start = out.stream_position()?;
        let mut compressed = ZlibEncoder::new(&mut out, Compression::fast());
        compressed.write_all(image.as_raw())?;
        compressed.finish()?;
        let length = out.stream_position()? - start;
        writeln!(out, "\nendstream\nendobj")?;
        begin_object(&mut out, &mut offsets)?;
        writeln!(out, "{length}\nendobj")?;
    }

    let start = out.stream_position()?;
    let size = offsets.len() + 1;
    writeln!(out, "xref\n0 {size}\n0000000000 65535 f ")?;
    for offset in offsets {
        writeln!(out, "{offset:010} 00000 n ")?;
    }
    writeln!(out, "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF")?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_second_page_never_replaces_existing_output() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("previous.pdf");
        fs::write(&output, b"prior contents").unwrap();
        let result = write_pages(&output, 2, |i| match i {
            0 => Ok((RgbImage::new(12, 8), 9.0, 6.0)),
            _ => Err("图片损坏".into()),
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&output).unwrap(), b"prior contents");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
