super::pdf_batch::bind_pdf_batch!(FlattenState, Flatten);

use crate::pdf::{
    ghostscript::{self, Operation},
    page_ops::page_count,
    raster_pdf,
    render::Document,
};
use std::path::{Path, PathBuf};

pub(super) fn rasterize(
    source: &Path,
    directory: &Path,
    dpi: u32,
) -> Result<(PathBuf, Option<String>), String> {
    // First freeze the default appearance using the same validation, field
    // regeneration and layer visibility rules as standard flattening.
    let temp = tempfile::tempdir_in(directory).map_err(|e| e.to_string())?;
    let (frozen, warning) = ghostscript::convert(Operation::Flatten, source, temp.path())?;
    let doc = Document::open(&frozen)?;
    let output = temp.path().join("raster.pdf");
    raster_pdf::write_pages(&output, doc.len(), |i| {
        let (w, h) = doc.size(i)?;
        Ok((doc.render_large(i, dpi)?, w, h))
    })?;
    if page_count(&output)? != doc.len() {
        return Err("重建后的页数不一致，未保存".into());
    }
    let staged = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    std::io::copy(
        &mut std::fs::File::open(output).map_err(|e| e.to_string())?,
        &mut staged.as_file(),
    )
    .map_err(|e| e.to_string())?;
    let path = ghostscript::publish(staged, source, directory, "扁平化")?;
    Ok((path, warning))
}

#[cfg(test)]
#[test]
fn image_mode_removes_text_objects_but_keeps_dimensions_and_collision_numbering() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("hello.pdf");
    std::fs::write(&input, include_bytes!("../page_tools/testdata/labels.pdf")).unwrap();
    std::fs::write(dir.path().join("hello_扁平化.pdf"), b"keep").unwrap();
    let (path, _) = rasterize(&input, dir.path(), 144).unwrap();
    assert!(path.ends_with("hello_扁平化 (2).pdf"));
    let size = Document::open(&input).unwrap().size(0).unwrap();
    let out = Document::open(&path).unwrap();
    assert_eq!(out.len(), 3);
    assert_eq!(out.size(0).unwrap(), size);
    assert!(out.page(0).unwrap().text().unwrap().all().trim().is_empty());
    assert!(
        out.render_at_dpi(0, 144)
            .unwrap()
            .pixels()
            .any(|p| p.0[0] < 200)
    );
}
