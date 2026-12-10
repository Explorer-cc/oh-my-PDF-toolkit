use crate::{ExtractState, RulePreview, pdf::extract_rule};

super::page_tools::bind_page_tool!(ExtractState, Extract, "提取结果.pdf", configure, set_page_count);

fn configure(state: &ExtractState<'_>) {
    state.on_preview_rule(|rule, count| match extract_rule::parse(rule.as_str(), count as usize) {
        Ok(selection) => RulePreview { valid: true, text: selection.summary().into() },
        Err(error) => RulePreview { valid: false, text: error.into() },
    });
}
