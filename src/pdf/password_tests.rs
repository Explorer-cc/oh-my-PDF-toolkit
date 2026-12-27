use super::*;
use tempfile::tempdir;

const SOURCE: &[u8] = include_bytes!("../tools/page_tools/testdata/labels.pdf");

fn encryption(path: &Path, password: &str) -> Value {
    let mut command = qpdf_command().unwrap();
    command
        .arg(path)
        .args([
            "--json=2",
            "--json-key=encrypt",
            "--suppress-password-recovery",
        ])
        .stdout(Stdio::piped());
    let result = invoke(&mut command, &format!("--password={password}\n")).unwrap();
    assert!(result.status.success());
    serde_json::from_slice::<Value>(&result.stdout).unwrap()["encrypt"].take()
}

#[test]
fn aes256_roundtrip_preserves_pages_and_significant_password_characters() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("原件.pdf");
    let locked = dir.path().join("protected.pdf");
    let opened = dir.path().join("open.pdf");
    fs::write(&source, SOURCE).unwrap();
    let password = "  --@=中文🔒 !\"'\\  ";
    execute(Operation::Add, &source, &locked, password).unwrap();
    let info = encryption(&locked, password);
    assert_eq!(info["parameters"]["bits"], 256);
    assert_eq!(info["parameters"]["method"], "AESv3");
    assert_eq!(info["userpasswordmatched"], true);
    assert_eq!(info["ownerpasswordmatched"], false);
    let encrypted_bytes = fs::read(&locked).unwrap();
    let required = qpdf_command()
        .unwrap()
        .arg("--requires-password")
        .arg(&locked)
        .output()
        .unwrap();
    assert_eq!(required.status.code(), Some(0));
    for wrong in [password.trim(), "unrelated", ""] {
        assert!(execute(Operation::Remove, &locked, &opened, wrong).is_err());
        assert!(!opened.exists());
    }
    assert!(execute(Operation::Add, &locked, &opened, password).is_err());
    assert!(!opened.exists());
    execute(Operation::Remove, &locked, &opened, password).unwrap();
    assert_eq!(encryption(&opened, "")["encrypted"], false);
    let pages = qpdf_command()
        .unwrap()
        .arg("--show-pages")
        .arg(&opened)
        .output()
        .unwrap();
    assert!(pages.status.success());
    let contents: Vec<_> = String::from_utf8(pages.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("    ")?.strip_suffix(" 0 R"))
        .map(|id| {
            let stream = qpdf_command()
                .unwrap()
                .arg(format!("--show-object={id}"))
                .arg("--filtered-stream-data")
                .arg(&opened)
                .output()
                .unwrap();
            assert!(stream.status.success());
            String::from_utf8(stream.stdout)
                .unwrap()
                .split_once('(')
                .unwrap()
                .1
                .split_once(')')
                .unwrap()
                .0
                .to_owned()
        })
        .collect();
    assert_eq!(contents, ["A", "B", "C"]);
    assert_eq!(fs::read(locked).unwrap(), encrypted_bytes);
    assert_eq!(fs::read(source).unwrap(), SOURCE);
}

#[test]
fn permissions_only_document_requires_its_nonempty_owner_password() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.pdf");
    let restricted = dir.path().join("restricted.pdf");
    let out = dir.path().join("out.pdf");
    fs::write(&source, SOURCE).unwrap();
    let mut command = qpdf_command().unwrap();
    command.arg(&source).arg(&restricted);
    let result = invoke(
        &mut command,
        "--encrypt\n--user-password=\n--owner-password=known owner\n--bits=256\n--print=none\n--\n",
    )
    .unwrap();
    assert!(result.status.success());
    for wrong in ["", "not the owner"] {
        assert!(execute(Operation::Remove, &restricted, &out, wrong).is_err());
        assert!(!out.exists());
    }
    assert!(execute(Operation::Add, &restricted, &out, "new").is_err());
    assert!(!out.exists());
    execute(Operation::Remove, &restricted, &out, "known owner").unwrap();
    assert_eq!(encryption(&out, "")["encrypted"], false);
}

#[test]
fn rejects_plain_input_for_removal_and_never_replaces_existing_paths() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.pdf");
    let out = dir.path().join("out.pdf");
    fs::write(&source, SOURCE).unwrap();
    assert!(
        execute(Operation::Remove, &source, &out, "known")
            .unwrap_err()
            .contains("未加密")
    );
    assert!(!out.exists());
    fs::write(&out, b"existing output").unwrap();
    assert!(execute(Operation::Add, &source, &out, "new").is_err());
    assert_eq!(fs::read(out).unwrap(), b"existing output");
    let alias = dir.path().join("alias.pdf");
    fs::hard_link(&source, &alias).unwrap();
    assert!(execute(Operation::Add, &source, &alias, "new").is_err());
    assert_eq!(fs::read(&alias).unwrap(), SOURCE);
    assert_eq!(fs::read(&source).unwrap(), SOURCE);
}

#[test]
fn enforces_utf8_byte_limit_without_accepting_truncated_credentials() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.pdf");
    let locked = dir.path().join("locked.pdf");
    let out = dir.path().join("out.pdf");
    fs::write(&source, SOURCE).unwrap();
    let password = format!("{}a", "界".repeat(42));
    let too_long = format!("{password}b");
    for invalid in ["", "a\0b", "a\rb", "a\nb", "a\u{1a}b", too_long.as_str()] {
        assert!(execute(Operation::Add, &source, &locked, invalid).is_err());
        assert!(!locked.exists());
    }
    execute(Operation::Add, &source, &locked, &password).unwrap();
    assert!(execute(Operation::Remove, &locked, &out, &too_long).is_err());
    assert!(!out.exists());
    execute(Operation::Remove, &locked, &out, &password).unwrap();
    assert_eq!(encryption(&out, "")["encrypted"], false);
}

#[test]
fn malformed_pdf_does_not_leave_a_partial_result() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("broken.pdf");
    let out = dir.path().join("out.pdf");
    fs::write(&source, b"%PDF-1.7\ntruncated").unwrap();
    for op in [Operation::Add, Operation::Remove] {
        assert!(execute(op, &source, &out, "valid").is_err());
        assert!(!out.exists());
        assert_eq!(fs::read(&source).unwrap(), b"%PDF-1.7\ntruncated");
    }
}

#[test]
fn legacy_password_match_must_not_rely_on_silent_truncation() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source.pdf");
    let locked = dir.path().join("legacy.pdf");
    let out = dir.path().join("out.pdf");
    fs::write(&source, SOURCE).unwrap();
    let password = "0123456789abcdef0123456789abcdef";
    let mut command = qpdf_command().unwrap();
    command.arg(&source).arg(&locked);
    let options = format!(
        "--encrypt\n--user-password={password}\n--owner-password=legacy owner\n--bits=128\n--use-aes=y\n--\n"
    );
    assert!(invoke(&mut command, &options).unwrap().status.success());
    assert!(execute(Operation::Remove, &locked, &out, &format!("{password}x")).is_err());
    assert!(!out.exists());
    execute(Operation::Remove, &locked, &out, password).unwrap();
    assert_eq!(encryption(&out, "")["encrypted"], false);
}

#[test]
fn permission_flags_and_change_require_known_password() {
    let dir = tempdir().unwrap();
    let plain = dir.path().join("a.pdf");
    let first = dir.path().join("b.pdf");
    let second = dir.path().join("c.pdf");
    fs::write(&plain, SOURCE).unwrap();
    let options = Settings {
        owner: "owner".into(),
        restrict_edit: true,
        restrict_print: true,
        ..Settings::default()
    };
    save(&plain, &first, None, Some(("open", &options))).unwrap();
    assert!(inspect(&first, "").unwrap().contains("打开密码"));
    let status = inspect(&first, "open").unwrap();
    assert!(
        status.contains("打印")
            && status.contains("编辑")
            && !status.contains("复制")
            && !status.contains("批注"),
        "{status}"
    );
    assert!(save(&first, &second, Some("bad"), Some(("changed", &options))).is_err());
    assert!(!second.exists());
    save(&first, &second, Some("owner"), Some(("changed", &options))).unwrap();
    assert!(inspect(&second, "open").is_err());
    assert!(inspect(&second, "changed").is_ok());
    assert!(inspect(&first, "open").is_ok());
    assert!(options.encryption("owner").is_err());
}
