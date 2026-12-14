use regex::Regex;
use voice_core::ReplacementRule;

/// Applies user-defined literal or regex replacements before LLM polishing.
pub fn apply_replacement_rules(input: &str, rules: &[ReplacementRule]) -> String {
    let mut output = input.to_string();
    for rule in rules.iter().filter(|r| r.enabled && !r.pattern.is_empty()) {
        if rule.is_regex {
            if let Ok(re) = Regex::new(&rule.pattern) {
                output = re.replace_all(&output, rule.replacement.as_str()).into_owned();
            }
        } else {
            output = output.replace(&rule.pattern, &rule.replacement);
        }
    }
    output
}

pub fn format_glossary(terms: &[String]) -> String {
    if terms.is_empty() {
        "（无额外专有名词）".to_string()
    } else {
        terms.join("、")
    }
}
