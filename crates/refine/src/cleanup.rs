use regex::Regex;

/// Strips accidental wrapping quotes/code fences and normalizes CJK-Latin spacing.
pub fn clean_llm_output(input: &str) -> String {
    let mut s = input.trim().to_string();

    // Strip accidental markdown code fences if the model wrapped the whole answer.
    if s.starts_with("```") && s.ends_with("```") {
        let lines: Vec<&str> = s.lines().collect();
        if lines.len() >= 3 {
            s = lines[1..lines.len() - 1].join("\n").trim().to_string();
        }
    }

    // Strip paired wrapping quotes added around the entire output.
    let paired_quotes = [('"', '"'), ('“', '”'), ('「', '」')];
    for (open, close) in paired_quotes {
        if s.starts_with(open) && s.ends_with(close) && s.chars().count() >= 2 {
            let inner = &s[open.len_utf8()..s.len() - close.len_utf8()];
            if !inner.contains(open) && !inner.contains(close) {
                s = inner.trim().to_string();
            }
        }
    }

    // Insert clean spacing between CJK characters and ASCII alphanumerics.
    if let (Ok(re_cjk_ascii), Ok(re_ascii_cjk)) = (
        Regex::new(r"([\p{Han}])([A-Za-z0-9])"),
        Regex::new(r"([A-Za-z0-9])([\p{Han}])"),
    ) {
        s = re_cjk_ascii.replace_all(&s, "$1 $2").into_owned();
        s = re_ascii_cjk.replace_all(&s, "$1 $2").into_owned();
    }

    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_quotes_and_normalizes_cjk_latin_spacing() {
        assert_eq!(
            clean_llm_output("“我们用Tauri2来做macOS客户端”"),
            "我们用 Tauri2 来做 macOS 客户端"
        );
    }

    #[test]
    fn strips_accidental_markdown_fence() {
        let wrapped = "```text\n请把会议改到周五下午三点。\n```";
        assert_eq!(clean_llm_output(wrapped), "请把会议改到周五下午三点。");
    }
}
