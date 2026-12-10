use std::fmt::Write;

use super::page_span;

type Span = (usize, usize); // Inclusive, one-based original page numbers.

enum Matches {
    List(Vec<Span>),
    Progression { first: usize, step: usize },
}

pub(crate) struct Selection {
    matches: Matches,
    matched: usize,
    total: usize,
    exclude: bool,
}

pub(crate) fn parse(text: &str, total: usize) -> Result<Selection, String> {
    let text = text.trim();
    let (exclude, rule) = match text.strip_prefix('!') {
        Some(rule) => (true, rule.trim_start()),
        None => (false, text),
    };
    if rule.is_empty() {
        return Err("请输入页码、范围或等差式".into());
    }
    if rule.contains('!') {
        return Err("排除符号 ! 只能在整条规则开头出现一次".into());
    }
    if total == 0 {
        return Err("PDF 中没有可处理的页面".into());
    }

    let (matches, matched) = if let Some((coefficient, tail)) = rule.split_once('n') {
        let invalid = "等差式请写成 2n 或 4n+1，步长必须是正整数";
        let number = |s: &str| {
            let s = s.trim();
            s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<usize>().ok()).flatten()
        };
        let step = number(coefficient).filter(|&n| n > 0).ok_or(invalid)?;
        let first = match tail.trim_start() {
            "" => step,
            tail => match number(tail.strip_prefix('+').ok_or(invalid)?).ok_or(invalid)? {
                0 => step, // n starts at zero, but page zero does not exist.
                start => start,
            },
        };
        let matched = if first > total { 0 } else { 1 + (total - first) / step };
        (Matches::Progression { first, step }, matched)
    } else {
        let mut spans = Vec::new();
        for part in rule.split([',', '，']) {
            let (first, last) = page_span(part)?;
            if last > total {
                return Err(format!("文件共 {total} 页，没有第 {last} 页"));
            }
            spans.push((first, last));
        }
        if exclude {
            spans.sort_unstable();
            spans.dedup_by(|next, previous| {
                if next.0 <= previous.1.saturating_add(1) {
                    previous.1 = previous.1.max(next.1);
                    true
                } else {
                    false
                }
            });
        }
        let matched = spans.iter().try_fold(0usize, |sum, &(first, last)| {
            sum.checked_add(last - first + 1).ok_or("选页范围过大")
        })?;
        (Matches::List(spans), matched)
    };

    if exclude && matched == total {
        return Err(format!("已排除全部 {total} 页，没有可保存的页面"));
    }
    if !exclude && matched == 0 {
        return Err(format!("文件共 {total} 页，没有符合规则的页面"));
    }
    Ok(Selection { matches, matched, total, exclude })
}

impl Selection {
    // Lists stay as intervals. Stepped pages are generated only as far as the caller reads.
    fn spans(&self) -> impl Iterator<Item = Span> + '_ {
        (0..self.matched).map_while(|i| match &self.matches {
            Matches::List(spans) => spans.get(i).copied(),
            Matches::Progression { first, step: 1 } => (i == 0).then_some((*first, self.total)),
            Matches::Progression { first, step } => {
                let page = first + i * step;
                Some((page, page))
            }
        })
    }

    pub(crate) fn summary(&self) -> String {
        const LIMIT: usize = 8;
        if self.matched == 0 {
            return format!("没有要跳过的页，保留 {} 页。", self.total);
        }
        let mut text = String::from(if self.exclude { "将跳过第 " } else { "将提取第 " });
        for (i, page) in self.spans().flat_map(|(a, b)| a..=b).take(LIMIT).enumerate() {
            if i > 0 {
                text.push('、');
            }
            write!(text, "{page}").expect("writing to a String cannot fail");
        }
        if self.matched > LIMIT {
            text.push('…');
        }
        if self.exclude {
            write!(text, " 页，保留 {} 页。", self.total - self.matched)
        } else {
            write!(text, " 页，共输出 {} 页。", self.matched)
        }.expect("writing to a String cannot fail");
        text
    }

    pub(super) fn range(&self) -> String {
        let mut text = String::new();
        let mut append = |first, last| {
            if !text.is_empty() {
                text.push(',');
            }
            write!(text, "{first}").expect("writing to a String cannot fail");
            if first != last {
                write!(text, "-{last}").expect("writing to a String cannot fail");
            }
        };
        if self.exclude {
            let mut skipped_through = 0;
            for (first, last) in self.spans() {
                if skipped_through < first - 1 {
                    append(skipped_through + 1, first - 1);
                }
                skipped_through = last;
            }
            if skipped_through < self.total {
                append(skipped_through + 1, self.total);
            }
        } else {
            for (first, last) in self.spans() {
                append(first, last);
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclude_every_fourth_page_starting_at_one() {
        let selection = parse(" ! 4n + 1 ", 18).unwrap();
        assert_eq!(selection.summary(), "将跳过第 1、5、9、13、17 页，保留 13 页。");
        assert_eq!(selection.range(), "2-4,6-8,10-12,14-16,18");
        assert_eq!(parse("!1,5,9,13", 18).unwrap().range(), "2-4,6-8,10-12,14-18");
    }

    #[test]
    fn odd_even_and_offsets_use_one_based_original_pages() {
        for (rule, expected) in [
            ("2n+1", "1,3,5,7,9"), ("!2n", "1,3,5,7,9"),
            ("2n", "2,4,6,8"), ("2n+0", "2,4,6,8"), ("!2n+1", "2,4,6,8"),
            ("2n+5", "5,7,9"), ("1n+3", "3-9"), ("!1n+3", "1-2"),
        ] {
            assert_eq!(parse(rule, 9).unwrap().range(), expected, "{rule}");
        }
    }

    #[test]
    fn manual_lists_preserve_order_and_repeats_except_when_excluded() {
        let input = "005，2 ,5, 3 – 5";
        let kept = parse(input, 9).unwrap();
        assert_eq!(kept.range(), "5,2,5,3-5");
        assert_eq!(kept.summary(), "将提取第 5、2、5、3、4、5 页，共输出 6 页。");
        let skipped = parse(&format!("!{input}"), 9).unwrap();
        assert_eq!(skipped.range(), "1,6-9");
        assert_eq!(skipped.summary(), "将跳过第 2、3、4、5 页，保留 5 页。");
    }

    #[test]
    fn a_formula_matching_nothing_can_only_be_excluded() {
        assert!(parse("4n+6", 5).is_err());
        let all = parse("!4n+6", 5).unwrap();
        assert_eq!(all.range(), "1-5");
        assert_eq!(all.summary(), "没有要跳过的页，保留 5 页。");
        assert!(parse("!1n", 1).is_err());
        assert!(parse("!1-2,1,2-5", 5).is_err());
        assert!(parse("!2n", 0).is_err());
    }

    #[test]
    fn malformed_mixed_or_out_of_bounds_rules_do_not_produce_a_selection() {
        for rule in ["", "  ", "!", "!!2n", "1,!2", "2n!", "0", "0n", "n+1", "2n+", "2n+-1",
            "2nn", "2n-1", "2n++1", "+2n", "2n+1 0", "2n,3", "1,2n", "2n+1,3n", "1-2-3",
            "1 2", "1,,2", "2-1", "2,", "3-19", "!19", "999999999999999999999999999n",
            "2n+999999999999999999999999999", "999999999999999999999999999"] {
            assert!(parse(rule, 18).is_err(), "{rule}");
        }
    }

    #[test]
    fn huge_ranges_and_formulas_have_bounded_previews() {
        let all = parse("1-2147483647", 2147483647).unwrap();
        assert_eq!(all.range(), "1-2147483647");
        assert_eq!(all.summary(), "将提取第 1、2、3、4、5、6、7、8… 页，共输出 2147483647 页。");
        let even = parse("!2n", usize::MAX).unwrap();
        assert_eq!(even.summary(), format!("将跳过第 2、4、6、8、10、12、14、16… 页，保留 {} 页。", usize::MAX / 2 + 1));
        let last = usize::MAX;
        assert_eq!(parse(&format!("!{last}n+{last}"), last).unwrap().range(), format!("1-{}", last - 1));
    }
}
