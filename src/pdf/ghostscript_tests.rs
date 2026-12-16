use super::*;
use crate::pdf::{password, qpdf_command};
use std::fs;
use tempfile::tempdir;

const LABELS: &[u8] = include_bytes!("../tools/page_tools/testdata/labels.pdf");

#[test]
fn text_becomes_painted_paths_not_images_or_empty_pages() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("样张 100%.pdf");
    fs::write(&source, LABELS).unwrap();
    let (output, warning) = convert(Operation::Outline, &source, dir.path()).unwrap();
    assert_eq!(output, dir.path().join("样张 100%_转曲.pdf"));
    assert_eq!(warning, None);
    assert_eq!(fs::read(&source).unwrap(), LABELS);
    assert_eq!(page_count(&output).unwrap(), 3);

    // The fixture contains only the letters A, B, C on separate pages. Check the
    // actual drawing operators, not the engine switches or PDF producer string.
    let qdf = qpdf_command().unwrap().args(["--qdf", "--object-streams=disable"])
        .arg(&output).arg("-").output().unwrap();
    assert!(qdf.status.success(), "{}", String::from_utf8_lossy(&qdf.stderr));
    let pdf = String::from_utf8_lossy(&qdf.stdout);
    assert!(!pdf.contains("/Type /Font"));
    assert!(!pdf.contains("/Subtype /Image"));
    let mut painted = 0;
    for stream in pdf.split("\nstream\n").skip(1) {
        let contents = stream.split_once("endstream").unwrap().0;
        let operators = contents.split_ascii_whitespace();
        if operators.clone().any(|op| matches!(op, "f" | "f*")) {
            assert!(operators.clone().any(|op| op == "m"));
            // A has straight sides; B and C have curves.
            assert_eq!(operators.clone().any(|op| op == "c"), painted > 0);
            painted += 1;
        }
    }
    assert_eq!(painted, 3);
}

#[test]
fn rejects_invalid_and_encrypted_files_without_leaving_output() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("文件.pdf");
    let locked = dir.path().join("加密.pdf");
    for (invalid, reason) in [
        (b"".as_slice(), "不完整"),
        (b"%!PS\nshowpage", "不是有效的 PDF"),
        (b"%PDF-1.7\ntruncated", "损坏"),
    ] {
        fs::write(&source, invalid).unwrap();
        for op in [Operation::Outline, Operation::Flatten] {
            let error = convert(op, &source, dir.path()).unwrap_err();
            assert!(error.contains(reason) && !error.contains("source.pdf"), "{error}");
        }
        assert_eq!(fs::read(&source).unwrap(), invalid);
    }
    fs::write(&source, LABELS).unwrap();
    password::execute(password::Operation::Add, &source, &locked, "known password").unwrap();
    let before = fs::read(&locked).unwrap();
    for op in [Operation::Outline, Operation::Flatten] {
        assert!(convert(op, &locked, dir.path()).unwrap_err().contains("密码"));
    }
    assert_eq!(fs::read(locked).unwrap(), before);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}
