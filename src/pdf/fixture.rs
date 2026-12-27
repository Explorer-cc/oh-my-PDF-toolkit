use std::{fmt::Write, fs, path::Path};

/// Build a real PDF with a classic xref and selectable text/vector drawing commands.
/// Uncompressed streams make it easy to specify the exact painted area in tests.
pub(crate) fn pdf(path: &Path, pages: &[(u32, u32, &str)]) {
    let kids: String = (0..pages.len())
        .map(|i| format!("{} 0 R ", 4 + i * 2))
        .collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    for (i, (w, h, stream)) in pages.iter().enumerate() {
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + i * 2));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{stream}\nendstream",
            stream.len()
        ));
    }
    let mut data = String::from("%PDF-1.4\n");
    let mut xref = String::from("0000000000 65535 f \n");
    for (i, obj) in objects.iter().enumerate() {
        writeln!(xref, "{:010} 00000 n ", data.len()).unwrap();
        writeln!(data, "{} 0 obj\n{obj}\nendobj", i + 1).unwrap();
    }
    let offset = data.len();
    let size = objects.len() + 1;
    writeln!(
        data,
        "xref\n0 {size}\n{xref}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF"
    )
    .unwrap();
    fs::write(path, data).unwrap();
}
