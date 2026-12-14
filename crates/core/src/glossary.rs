use pinyin::ToPinyinMulti;

fn is_han(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
    )
}

fn char_pinyins(c: char) -> Vec<&'static str> {
    match c.to_pinyin_multi() {
        Some(multi) => {
            let mut out: Vec<&'static str> = multi.into_iter().map(|p| p.plain()).collect();
            out.sort_unstable();
            out.dedup();
            out
        }
        None => Vec::new(),
    }
}

fn split_initial_final(syllable: &str) -> (&str, &str) {
    for ini in ["zh", "ch", "sh"] {
        if let Some(rest) = syllable.strip_prefix(ini) {
            return (ini, rest);
        }
    }
    for ini in [
        "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "j", "q", "x", "r", "z", "c", "s",
        "y", "w",
    ] {
        if let Some(rest) = syllable.strip_prefix(ini) {
            return (ini, rest);
        }
    }
    ("", syllable)
}

fn initials_confusable(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    const GROUPS: &[&[&str]] = &[
        &["z", "zh", "c", "ch", "s", "sh"],
        &["n", "l"],
        &["f", "h"],
        &["b", "p"],
        &["d", "t"],
        &["g", "k"],
        &["j", "q", "x"],
    ];
    GROUPS
        .iter()
        .any(|grp| grp.contains(&a) && grp.contains(&b))
}

fn finals_confusable(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    const PAIRS: &[(&str, &str)] = &[
        ("in", "ing"),
        ("en", "eng"),
        ("an", "ang"),
        ("ian", "iang"),
        ("uan", "uang"),
        ("un", "ong"),
        ("u", "ou"),
    ];
    PAIRS
        .iter()
        .any(|&(x, y)| (a == x && b == y) || (a == y && b == x))
}

fn syllables_exact(a: &[&str], b: &[&str]) -> bool {
    a.iter().any(|x| b.contains(x))
}

fn syllables_near(a: &[&str], b: &[&str]) -> bool {
    for &sa in a {
        let (ia, fa) = split_initial_final(sa);
        for &sb in b {
            let (ib, fb) = split_initial_final(sb);
            if fa == fb && initials_confusable(ia, ib) {
                return true;
            }
            if ia == ib && finals_confusable(fa, fb) {
                return true;
            }
        }
    }
    false
}

fn apply_cjk_term(text: &str, term: &str) -> String {
    let term_chars: Vec<char> = term.chars().collect();
    let n = term_chars.len();
    if n < 2 || !term_chars.iter().all(|&c| is_han(c)) {
        return text.to_string();
    }

    let term_pys: Vec<Vec<&'static str>> = term_chars.iter().map(|&c| char_pinyins(c)).collect();
    if term_pys.iter().any(|v| v.is_empty()) {
        return text.to_string();
    }

    let src_chars: Vec<char> = text.chars().collect();
    if src_chars.len() < n {
        return text.to_string();
    }
    let src_pys: Vec<Vec<&'static str>> = src_chars.iter().map(|&c| char_pinyins(c)).collect();

    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < src_chars.len() {
        if i + n <= src_chars.len()
            && src_chars[i..i + n].iter().all(|&c| is_han(c))
            && src_chars[i..i + n] != term_chars[..]
        {
            let mut exact_count = 0usize;
            let mut near_count = 0usize;
            for k in 0..n {
                if syllables_exact(&src_pys[i + k], &term_pys[k]) {
                    exact_count += 1;
                } else if syllables_near(&src_pys[i + k], &term_pys[k]) {
                    near_count += 1;
                }
            }

            // Allow either all syllables exact-pinyin matched, OR at most 1 confusable
            // Chinese ASR homophone syllable (e.g. z/s "所注" -> "作助", n/l, in/ing)
            // while all other syllables match exactly.
            let matched = exact_count == n || (exact_count == n - 1 && near_count == 1);
            if matched {
                out.push_str(term);
                i += n;
                continue;
            }
        }
        out.push(src_chars[i]);
        i += 1;
    }
    out
}

fn is_ascii_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn apply_latin_term(text: &str, term: &str) -> String {
    let lower_term = term.to_ascii_lowercase();
    if lower_term.is_empty() {
        return text.to_string();
    }
    let lower_text = text.to_ascii_lowercase();
    if lower_text.len() != text.len() {
        // Fallback char-level scan if non-ASCII case changed byte length.
        return text.to_string();
    }

    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    while let Some(rel) = lower_text[pos..].find(&lower_term) {
        let start = pos + rel;
        let end = start + lower_term.len();
        let before_ok = text[..start]
            .chars()
            .next_back()
            .map(|c| !is_ascii_word_char(c))
            .unwrap_or(true);
        let after_ok = text[end..]
            .chars()
            .next()
            .map(|c| !is_ascii_word_char(c))
            .unwrap_or(true);

        out.push_str(&text[pos..start]);
        if before_ok && after_ok {
            out.push_str(term);
        } else {
            out.push_str(&text[start..end]);
        }
        pos = end;
    }
    out.push_str(&text[pos..]);
    out
}

/// Applies user's personal dictionary locally in < 1ms for both streaming previews and final output.
/// Works identically in Pure Local Direct Mode, Local + Cloud Refine Mode, and Cloud Mode.
pub fn apply_personal_dictionary(text: &str, terms: &[String]) -> String {
    if text.is_empty() || terms.is_empty() {
        return text.to_string();
    }

    let mut sorted: Vec<&str> = terms
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    // Longer terms first so "作家助手" wins before "作助".
    sorted.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));
    sorted.dedup();

    let mut current = text.to_string();
    for term in sorted {
        if term.chars().all(is_han) {
            current = apply_cjk_term(&current, term);
        } else if term.is_ascii() {
            current = apply_latin_term(&current, term);
        }
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrects_exact_and_near_homophones_for_chinese_personal_terms() {
        let dict = vec!["作助".to_string()];
        assert_eq!(apply_personal_dictionary("作主", &dict), "作助");
        assert_eq!(apply_personal_dictionary("做主", &dict), "作助");
        assert_eq!(apply_personal_dictionary("所注", &dict), "作助");
        assert_eq!(
            apply_personal_dictionary("请打开作主帮我看一下数据", &dict),
            "请打开作助帮我看一下数据"
        );
    }

    #[test]
    fn does_not_falsely_replace_unrelated_chinese_words() {
        let dict = vec!["作助".to_string()];
        assert_eq!(
            apply_personal_dictionary("我们今天说话左右看看", &dict),
            "我们今天说话左右看看"
        );
    }

    #[test]
    fn prefers_longer_dictionary_terms_first_and_fixes_english_casing() {
        let dict = vec![
            "作助".to_string(),
            "作家助手".to_string(),
            "Tauri v2".to_string(),
        ];
        assert_eq!(
            apply_personal_dictionary("用 tauri v2 打开做家注手和作主", &dict),
            "用 Tauri v2 打开作家助手和作助"
        );
    }
}
