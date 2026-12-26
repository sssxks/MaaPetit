use std::{collections::HashMap, sync::LazyLock};

#[derive(serde::Deserialize)]
struct Terms {
    traditional: String,
    simplified: String,
    ui: HashMap<String, String>,
}

struct Ocr {
    chars: HashMap<char, char>,
    aliases: Vec<(String, String)>,
}

static OCR: LazyLock<Ocr> = LazyLock::new(|| {
    let terms: Terms = serde_json::from_str(include_str!(
        "../../../../../../src/maapetit/agent/ocr_terms.json"
    ))
    .expect("embedded OCR terms");
    let chars = terms
        .traditional
        .chars()
        .zip(terms.simplified.chars())
        .collect();
    let mut aliases: Vec<_> = terms.ui.into_iter().collect();
    aliases.sort_unstable_by_key(|(word, _)| std::cmp::Reverse(word.len()));
    Ocr { chars, aliases }
});

/// Match the longest regional term once, without translating its replacement again.
pub(super) fn normalize(text: &str) -> String {
    if text.is_ascii() {
        return text.to_owned();
    }
    let terms = &*OCR;
    let simplified: String = text
        .chars()
        .map(|c| terms.chars.get(&c).copied().unwrap_or(c))
        .collect();
    let mut output = String::new();
    let mut start = 0;
    for (i, _) in simplified.char_indices() {
        if i < start {
            continue;
        }
        if let Some((word, replacement)) = terms
            .aliases
            .iter()
            .find(|(word, _)| simplified[i..].starts_with(word))
        {
            output.push_str(&simplified[start..i]);
            output.push_str(replacement);
            start = i + word.len();
        }
    }
    if start == 0 {
        return simplified;
    }
    output.push_str(&simplified[start..]);
    output
}

#[cfg(test)]
mod tests {
    #[test]
    fn translates_ui_terms_without_losing_raw_identifiers() {
        assert_eq!(
            super::normalize("奇物百貨／活動中心 ABC-123"),
            "奇物商城／活动中心 ABC-123"
        );
        assert_eq!(
            super::normalize("網路逾時，請重新登入"),
            "网络超时，请重新登录"
        );
    }
}
