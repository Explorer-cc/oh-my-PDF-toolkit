use super::{MergeInput, merge, pages, protect_output, qpdf_command};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempPath};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    Split,
    Extract,
    Reorder,
}

pub(crate) fn page_count(source: &Path) -> Result<usize, String> {
    let mut command = qpdf_command()?;
    let path = std::path::absolute(source).map_err(|e| format!("无法解析输入路径：{e}"))?;
    #[cfg(windows)]
    let mut aliases = None;
    #[cfg(windows)]
    let path = super::windows_input(path, 0, &mut aliases, &mut command)
        .map_err(|e| format!("无法读取输入文件：{e}"))?;
    let result = command
        .arg("--show-npages")
        .arg(path)
        .output()
        .map_err(|e| {
            format!(
                "无法运行 qpdf（{}）：{e}",
                command.get_program().to_string_lossy()
            )
        })?;
    if !matches!(result.status.code(), Some(0 | 3)) {
        return Err(format!(
            "无法读取页数（{}）：{}",
            result.status,
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    String::from_utf8_lossy(&result.stdout)
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| "PDF 中没有可处理的页面".into())
}

pub(super) fn ensure_new(path: &Path, source: &Path) -> Result<(), String> {
    protect_output(path, [source])?;
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(format!("目标已存在，请另选位置：{}", path.display())),
        Err(e) => Err(format!("无法检查 {}：{e}", path.display())),
    }
}

fn validate(operation: Operation, selector: &str, count: usize) -> Result<(), String> {
    if selector.trim().is_empty() {
        return Err("请输入页码或范围".into());
    }
    let selected = pages(selector, count)?;
    if operation == Operation::Reorder {
        if selected.len() != count {
            return Err(format!("重排必须列出全部 {count} 页，每页一次"));
        }
        let mut seen = vec![false; count];
        for index in selected {
            if std::mem::replace(&mut seen[index], true) {
                return Err(format!("第 {} 页重复，请让每页只出现一次", index + 1));
            }
        }
    }
    Ok(())
}

fn split_path(source: &Path, folder: &Path, part: usize) -> Result<PathBuf, String> {
    let mut name = source.file_stem().ok_or("无法确定输入文件名")?.to_owned();
    name.push(format!("-{part:03}.pdf"));
    Ok(folder.join(name))
}

#[derive(Clone, Copy, Default)]
pub(crate) enum SplitBy {
    #[default]
    Ranges,
    Fixed,
    Singles,
    Parity,
    Lines,
}

fn groups(how: SplitBy, selector: &str, count: usize) -> Result<Vec<String>, String> {
    match how {
        SplitBy::Ranges => Ok(selector
            .split([',', '，', ';', '；'])
            .map(str::to_string)
            .collect()),
        SplitBy::Fixed | SplitBy::Singles => {
            let chunk = if matches!(how, SplitBy::Singles) {
                1
            } else {
                selector
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("每份页数须为正整数")?
            };
            Ok((1..=count)
                .step_by(chunk)
                .map(|a| format!("{a}-{}", a.saturating_add(chunk - 1).min(count)))
                .collect())
        }
        SplitBy::Parity => Ok((1..=count.min(2))
            .map(|a| {
                (a..=count)
                    .step_by(2)
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .collect()),
        SplitBy::Lines => {
            let groups: Vec<_> = selector
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            if groups.is_empty() {
                return Err("请至少填写一组页码".into());
            }
            Ok(groups)
        }
    }
}

pub(crate) fn execute(
    operation: Operation,
    source: &Path,
    selector: &str,
    output: &Path,
) -> Result<String, String> {
    execute_with(operation, source, selector, output, SplitBy::Ranges)
}

pub(crate) fn execute_with(
    operation: Operation,
    source: &Path,
    selector: &str,
    output: &Path,
    how: SplitBy,
) -> Result<String, String> {
    // Re-read the count at execution: the selected file may have changed since picking it.
    let count = page_count(source)?;
    let mut plan = Vec::new();
    if operation == Operation::Split {
        for (index, group) in groups(how, selector, count)?.iter().enumerate() {
            validate(operation, group, count).map_err(|e| format!("第 {} 份：{e}", index + 1))?;
            let target = split_path(source, output, index + 1)?;
            ensure_new(&target, source)?;
            plan.push((group.to_owned(), target));
        }
    } else {
        let selector = if operation == Operation::Extract {
            super::extract_rule::parse(selector, count)?.range()
        } else {
            validate(operation, selector, count)?;
            selector.to_owned()
        };
        ensure_new(output, source)?;
        plan.push((selector, output.to_path_buf()));
    }

    // Finish every qpdf job before publishing any file. Each final name is claimed
    // without replacement, even if another task creates it after preflight.
    let mut staged = Vec::with_capacity(plan.len());
    let mut warnings = Vec::new();
    for (range, target) in plan {
        let folder = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let temp = NamedTempFile::new_in(folder)
            .map_err(|e| format!("无法在 {} 创建文件：{e}", folder.display()))?
            .into_temp_path();
        let input = MergeInput {
            path: source.to_path_buf(),
            pages: range,
        };
        if let Some(warning) = merge(&[input], &temp)?
            && !warnings.contains(&warning)
        {
            warnings.push(warning);
        }
        staged.push((temp, target));
    }
    let total = staged.len();
    publish(staged)?;
    let mut message = format!("已保存 {total} 份 PDF");
    for warning in warnings {
        message.push('\n');
        message.push_str(&warning);
    }
    Ok(message)
}

fn publish(staged: Vec<(TempPath, PathBuf)>) -> Result<(), String> {
    let mut saved = Vec::with_capacity(staged.len());
    for (temp, target) in staged {
        if let Err(e) = temp.persist_noclobber(&target) {
            let mut message = format!("无法保存 {}：{}", target.display(), e.error);
            for path in saved {
                if let Err(cleanup) = fs::remove_file(&path) {
                    message.push_str(&format!(
                        "\n无法撤回 {}：{cleanup}",
                        PathBuf::as_path(&path).display()
                    ));
                }
            }
            return Err(message);
        }
        saved.push(target);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{TempDir, tempdir};

    const SOURCE: &[u8] = include_bytes!("../tools/page_tools/testdata/labels.pdf");

    fn fixture() -> (TempDir, PathBuf) {
        let dir = tempdir().unwrap();
        let source = dir.path().join("三页.pdf");
        fs::write(&source, SOURCE).unwrap();
        (dir, source)
    }

    fn inspect(path: &Path, args: &[&str]) -> String {
        let result = qpdf_command()
            .unwrap()
            .args(args)
            .arg(path)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    }

    // Read the text operators in page-tree order, not the PDF's object order.
    fn labels(path: &Path) -> Vec<String> {
        inspect(path, &["--show-pages"])
            .lines()
            .filter_map(|line| {
                let object = line.strip_prefix("    ")?.strip_suffix(" 0 R").unwrap();
                let stream = inspect(
                    path,
                    &[&format!("--show-object={object}"), "--filtered-stream-data"],
                );
                Some(
                    stream
                        .split_once('(')
                        .unwrap()
                        .1
                        .split_once(')')
                        .unwrap()
                        .0
                        .to_owned(),
                )
            })
            .collect()
    }

    #[test]
    fn split_writes_each_range_as_a_separate_structural_pdf() {
        let (dir, source) = fixture();
        execute(Operation::Split, &source, "2–3，1", dir.path()).unwrap();
        assert_eq!(labels(&dir.path().join("三页-001.pdf")), ["B", "C"]);
        assert_eq!(labels(&dir.path().join("三页-002.pdf")), ["A"]);
    }

    #[test]
    fn extraction_preserves_noncontiguous_and_repeated_pages() {
        let (dir, source) = fixture();
        let out = dir.path().join("out.pdf");
        execute(Operation::Extract, &source, "3,1,3", &out).unwrap();
        assert_eq!(labels(&out), ["C", "A", "C"]);
    }

    #[test]
    fn extraction_formulas_use_original_page_numbers_and_never_save_empty_output() {
        let (dir, source) = fixture();
        for (rule, expected) in [
            ("2n+1", vec!["A", "C"]),
            ("2n", vec!["B"]),
            ("!4n+1", vec!["B", "C"]),
        ] {
            let out = dir.path().join(format!("{rule}.pdf"));
            execute(Operation::Extract, &source, rule, &out).unwrap();
            assert_eq!(labels(&out), expected);
        }
        let empty = dir.path().join("empty.pdf");
        assert!(execute(Operation::Extract, &source, "!1-3", &empty).is_err());
        assert!(!empty.exists());
        assert_eq!(fs::read(source).unwrap(), SOURCE);
    }

    #[test]
    fn long_extract_selection_is_not_limited_by_command_line_length() {
        let (dir, source) = fixture();
        let output = dir.path().join("long.pdf");
        let rule = "2,".repeat(16_384) + "3";
        execute(Operation::Extract, &source, &rule, &output).unwrap();
        assert_eq!(page_count(&output).unwrap(), 16_385);
    }

    #[test]
    fn reorder_requires_a_complete_permutation() {
        let (dir, source) = fixture();
        let out = dir.path().join("out.pdf");
        for bad in ["2,1", "2,1,2", "3,2,4"] {
            assert!(execute(Operation::Reorder, &source, bad, &out).is_err());
            assert!(!out.exists());
        }
        execute(Operation::Reorder, &source, "3,1–2", &out).unwrap();
        assert_eq!(labels(&out), ["C", "A", "B"]);
    }

    #[test]
    fn split_late_collision_or_invalid_range_leaves_no_earlier_output() {
        let (dir, source) = fixture();
        let existing = dir.path().join("三页-002.pdf");
        fs::write(&existing, b"keep").unwrap();
        for spec in ["1,2-3", "1,4", "1,"] {
            assert!(execute(Operation::Split, &source, spec, dir.path()).is_err());
            assert!(!dir.path().join("三页-001.pdf").exists());
            assert_eq!(fs::read(&existing).unwrap(), b"keep");
        }
    }

    #[test]
    fn a_collision_after_staging_rolls_back_only_the_new_outputs() {
        let dir = tempdir().unwrap();
        let a = dir.path().join("one.pdf");
        let b = dir.path().join("two.pdf");
        let stage = || NamedTempFile::new_in(dir.path()).unwrap().into_temp_path();
        let staged = vec![(stage(), a.clone()), (stage(), b.clone())];
        fs::write(&b, b"from another task").unwrap();
        assert!(publish(staged).is_err());
        assert!(!a.exists());
        assert_eq!(fs::read(&b).unwrap(), b"from another task");
    }

    #[test]
    fn existing_output_and_source_alias_stay_untouched() {
        let (dir, source) = fixture();
        let alias = dir.path().join("alias.pdf");
        let previous = dir.path().join("previous.pdf");
        fs::hard_link(&source, &alias).unwrap();
        fs::write(&previous, b"keep").unwrap();
        for out in [&source, &alias, &previous] {
            assert!(execute(Operation::Extract, &source, "2", out).is_err());
        }
        assert_eq!(fs::read(&source).unwrap(), SOURCE);
        assert_eq!(fs::read(&previous).unwrap(), b"keep");
    }

    #[test]
    fn split_modes_keep_the_final_chunk_and_each_group_order() {
        let (dir, source) = fixture();
        for (folder, mode, rule, expected) in [
            (
                "fixed",
                SplitBy::Fixed,
                "2",
                vec![vec!["A", "B"], vec!["C"]],
            ),
            (
                "single",
                SplitBy::Singles,
                "",
                vec![vec!["A"], vec!["B"], vec!["C"]],
            ),
            (
                "parity",
                SplitBy::Parity,
                "",
                vec![vec!["A", "C"], vec!["B"]],
            ),
            (
                "custom",
                SplitBy::Lines,
                "3，1\n2",
                vec![vec!["C", "A"], vec!["B"]],
            ),
        ] {
            let out = dir.path().join(folder);
            fs::create_dir(&out).unwrap();
            execute_with(Operation::Split, &source, rule, &out, mode).unwrap();
            for (i, part) in expected.iter().enumerate() {
                assert_eq!(labels(&split_path(&source, &out, i + 1).unwrap()), *part);
            }
        }
        assert!(groups(SplitBy::Fixed, "0", 3).is_err());
        assert!(groups(SplitBy::Lines, " ", 3).is_err());
    }

    #[test]
    fn collating_respects_reverse_per_file_and_uneven_page_counts() {
        let (dir, source) = fixture();
        let first = MergeInput {
            path: source.clone(),
            pages: String::new(),
        };
        let second = MergeInput {
            path: source.clone(),
            pages: "1,3".to_owned(),
        };
        let out = dir.path().join("mixed.pdf");
        crate::pdf::page_edit::mix(&[first, second], &out, &[true, true], true).unwrap();
        assert_eq!(labels(&out), ["C", "C", "B", "A", "A"]);
        let out = dir.path().join("reverse.pdf");
        crate::pdf::page_edit::mix(
            &[MergeInput {
                path: source,
                pages: "2-3,1".to_owned(),
            }],
            &out,
            &[true],
            false,
        )
        .unwrap();
        assert_eq!(labels(&out), ["A", "C", "B"]);
    }
}
