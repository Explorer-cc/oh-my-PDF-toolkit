use std::fmt::Write as _;
use std::fs;

use super::*;
use tempfile::tempdir;

fn input(path: &Path, pages: &str) -> MergeInput {
    MergeInput { path: path.into(), pages: pages.into() }
}

// A complete classic-xref PDF. Each label is visible on its own page.
fn write_pdf(path: &Path, labels: &[&str], damaged_xref: bool) {
    let kids: String = (0..labels.len()).map(|i| format!("{} 0 R ", 4 + 2 * i)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", labels.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    for (i, label) in labels.iter().enumerate() {
        let stream = format!("BT /F1 18 Tf 36 100 Td ({label}) Tj ET\n");
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 240 160] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + 2 * i
        ));
        objects.push(format!("<< /Length {} >>\nstream\n{stream}endstream", stream.len()));
    }
    let mut pdf = String::from("%PDF-1.4\n");
    let mut entries = String::from("0000000000 65535 f \n");
    for (i, object) in objects.iter().enumerate() {
        writeln!(entries, "{:010} 00000 n ", pdf.len()).unwrap();
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", i + 1).unwrap();
    }
    let xref = if damaged_xref { 1 } else { pdf.len() };
    let size = objects.len() + 1;
    writeln!(pdf, "xref\n0 {size}\n{entries}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF").unwrap();
    fs::write(path, pdf).unwrap();
}

fn inspect(pdf: &Path, args: &[&str]) -> String {
    let output = qpdf_command().unwrap().args(args).arg(pdf).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

// Resolve each page's content reference in page-tree order, not physical object order.
fn visible_labels(pdf: &Path) -> Vec<String> {
    inspect(pdf, &["--show-pages"]).lines().filter_map(|line| {
        let reference = line.strip_prefix("    ")?.strip_suffix(" 0 R").unwrap();
        let stream = inspect(pdf, &[&format!("--show-object={reference}"), "--filtered-stream-data"]);
        Some(stream.split_once('(').unwrap().1.split_once(')').unwrap().0.to_string())
    }).collect()
}

#[test]
fn merge_respects_input_order_selected_ranges_and_repeated_pages() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("甲 A.pdf");
    let b = dir.path().join("乙 B.pdf");
    let output = dir.path().join("结果.pdf");
    write_pdf(&a, &["A1", "A2", "A3"], false);
    write_pdf(&b, &["B1", "B2"], false);
    fs::write(&output, "previous result").unwrap();
    let result = merge(&[input(&b, ""), input(&a, "3, 1–2,1")], &output);
    assert_eq!(result, Ok(None));
    assert_eq!(visible_labels(&output), ["B1", "B2", "A3", "A1", "A2", "A1"]);
}

#[test]
fn recoverable_damage_returns_warnings_and_saves_readable_result() {
    let dir = tempdir().unwrap();
    let broken = dir.path().join("recoverable.pdf");
    let output = dir.path().join("result.pdf");
    write_pdf(&broken, &["recovered"], true);
    let warning = merge(&[input(&broken, "")], &output).unwrap().unwrap();
    assert!(warning.contains("recoverable.pdf"), "{warning}");
    assert_eq!(visible_labels(&output), ["recovered"]);
}

#[test]
fn out_of_bounds_page_preserves_previous_output_and_input() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("one.pdf");
    let output = dir.path().join("result.pdf");
    write_pdf(&a, &["only"], false);
    fs::write(&output, "previous result").unwrap();
    let error = merge(&[input(&a, "2")], &output).unwrap_err();
    assert!(error.contains("qpdf"), "{error}");
    assert_eq!(fs::read(&output).unwrap(), b"previous result");
    assert_eq!(visible_labels(&a), ["only"]);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn output_may_not_alias_an_input() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("one.pdf");
    let alias = dir.path().join("two.pdf");
    write_pdf(&a, &["one", "two"], false);
    fs::hard_link(&a, &alias).unwrap();
    for output in [&a, &alias] {
        assert!(merge(&[input(&a, "2")], output).is_err());
        assert_eq!(visible_labels(output), ["one", "two"]);
    }
}

#[test]
fn ranges_reject_malformed_or_unsupported_selectors() {
    for invalid in ["0", "-1", "1-", "1,,2", "1,", "2-1", "1-2-3", "1 2", "+2", "z", "99999999999"] {
        assert!(page_range(invalid).is_err(), "{invalid}");
    }
    assert_eq!(page_range(" 002，5, 8 – 12 ").unwrap(), "2,5,8-12");
}

#[cfg(unix)]
#[test]
fn non_utf8_paths_are_not_converted_to_display_strings() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempdir().unwrap();
    let source = dir.path().join(OsStr::from_bytes(b"in\xff.pdf"));
    let output = dir.path().join(OsStr::from_bytes(b"out\xfe.pdf"));
    write_pdf(&source, &["native path"], false);
    assert_eq!(merge(&[input(&source, "")], &output), Ok(None));
    assert_eq!(visible_labels(&output), ["native path"]);
}

#[cfg(windows)]
#[test]
fn unpaired_utf16_in_filenames_does_not_change_which_pdf_is_read() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    let dir = tempdir().unwrap();
    let path = |unit| dir.path().join(OsString::from_wide(&[unit, 46, 112, 100, 102]));
    let a = path(0xd800);
    let b = path(0xd801);
    let output = path(0xd802);
    write_pdf(&a, &["A"], false);
    write_pdf(&b, &["B"], false);
    assert_eq!(merge(&[input(&b, ""), input(&a, "")], &output), Ok(None));
    // The inspector invokes the unmodified upstream CLI directly.
    let readable = dir.path().join("result.pdf");
    fs::rename(output, &readable).unwrap();
    assert_eq!(visible_labels(&readable), ["B", "A"]);
}
