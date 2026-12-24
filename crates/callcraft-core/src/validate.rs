use std::sync::OnceLock;

use jsonschema::Validator;
use regex::Regex;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::scenario::{Disclosure, FORMAT_ID, Scenario, parse_utterance_pair};

const SCHEMA_JSON: &str = include_str!("../../../schemas/scenario.v0.1.schema.json");

#[derive(Debug, thiserror::Error)]
pub enum ValidationError {
    #[error("YAML parse error: {0}")]
    Yaml(String),
    #[error("scenario validation failed:\n{0}")]
    Invalid(String),
}

#[derive(Debug, Clone)]
pub struct Validated {
    pub scenario: Scenario,
    /// Non-fatal findings (content policy, rubric items without anchors, ...).
    pub warnings: Vec<String>,
}

pub fn validate_yaml(text: &str, strict: bool) -> Result<Validated, ValidationError> {
    let value: Value = parse_yaml_limited(text).map_err(ValidationError::Yaml)?;
    validate_value(&value, strict)
}

/// Parse untrusted YAML with explicit resource limits. Scenario files and pack
/// manifests are small; the limits keep imports from becoming parser bombs.
pub fn parse_yaml_limited<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    const MAX_INPUT_BYTES: usize = 4 * 1024 * 1024;
    if text.len() > MAX_INPUT_BYTES {
        return Err(format!("YAML input exceeds {MAX_INPUT_BYTES} bytes"));
    }
    let options = serde_saphyr::options! {
        budget: serde_saphyr::budget! {
            max_documents: 1,
            max_events: 500_000,
            max_aliases: 64,
            max_anchors: 64,
            max_depth: 32,
            max_nodes: 100_000,
            max_total_scalar_bytes: 8 * 1024 * 1024,
        },
        alias_limits: serde_saphyr::alias_limits! {
            max_total_replayed_events: 100_000,
            max_replay_stack_depth: 16,
            max_alias_expansions_per_anchor: 64,
        },
    };
    serde_saphyr::from_str_with_options(text, options).map_err(|error| error.to_string())
}

pub fn validate_value(value: &Value, strict: bool) -> Result<Validated, ValidationError> {
    let schema_findings = schema_errors(value);
    if !schema_findings.is_empty() {
        return Err(ValidationError::Invalid(schema_findings.join("\n")));
    }

    let scenario: Scenario = serde_json::from_value(value.clone())
        .map_err(|e| ValidationError::Invalid(format!("type mismatch: {e}")))?;

    let semantic = semantic_errors(&scenario);
    if !semantic.is_empty() {
        return Err(ValidationError::Invalid(semantic.join("\n")));
    }

    let warnings = content_policy(&scenario);
    if strict && !warnings.is_empty() {
        return Err(ValidationError::Invalid(format!(
            "content policy (strict):\n{}",
            warnings.join("\n")
        )));
    }

    Ok(Validated { scenario, warnings })
}

/// Render a validated scenario back to YAML. The authoring round-trip lives
/// here so the YAML crate stays inside the core.
pub fn render_yaml(scenario: &Scenario) -> Result<String, String> {
    serde_saphyr::to_string(scenario).map_err(|error| error.to_string())
}

fn validator() -> &'static Validator {
    static VALIDATOR: OnceLock<Validator> = OnceLock::new();
    VALIDATOR.get_or_init(|| {
        let schema: Value =
            serde_json::from_str(SCHEMA_JSON).expect("embedded scenario schema is valid JSON");
        jsonschema::validator_for(&schema).expect("embedded scenario schema compiles")
    })
}

fn schema_errors(value: &Value) -> Vec<String> {
    let mut findings: Vec<String> = validator()
        .iter_errors(value)
        .map(|err| format!("{}: {err}", err.instance_path()))
        .collect();
    findings.sort();
    findings
}

fn semantic_errors(scenario: &Scenario) -> Vec<String> {
    let mut problems = Vec::new();

    if scenario.format != FORMAT_ID {
        problems.push(format!(
            "format must be '{FORMAT_ID}', found '{}'",
            scenario.format
        ));
    }

    let mut facts_by_id = std::collections::BTreeMap::new();
    for fact in &scenario.facts {
        if facts_by_id.insert(fact.id.as_str(), fact).is_some() {
            problems.push(format!("duplicate fact id '{}'", fact.id));
        }
        if fact.disclosure == Disclosure::AfterEvent && fact.requires_event.is_none() {
            problems.push(format!(
                "fact '{}' uses after_event without requires_event",
                fact.id
            ));
        }
    }

    let mut item_ids = std::collections::BTreeSet::new();
    for item in &scenario.rubric.items {
        if !item_ids.insert(item.id.clone()) {
            problems.push(format!("duplicate rubric item id '{}'", item.id));
        }
        if let Some(anchors) = &item.anchors {
            let group_count = usize::from(!anchors.any_of.is_empty())
                + usize::from(!anchors.all_of.is_empty())
                + usize::from(anchors.direct_anchor().is_some());
            if group_count > 1 {
                problems.push(format!(
                    "rubric item '{}' mixes multiple anchor groups (use only one of any_of, all_of, or a direct anchor)",
                    item.id
                ));
            }
        }
        let all_anchors = item
            .anchors
            .as_ref()
            .map(|anchors| anchors.all())
            .unwrap_or_default();
        if all_anchors.is_empty() {
            problems.push(format!(
                "rubric item '{}' has no anchors; it can never pass",
                item.id
            ));
            continue;
        }
        for anchor in all_anchors {
            let anchor_kind_count = usize::from(anchor.transcript_regex.is_some())
                + usize::from(anchor.utterance_pair.is_some())
                + usize::from(anchor.event.is_some());
            if anchor_kind_count == 0 {
                problems.push(format!(
                    "rubric item '{}' contains an empty anchor",
                    item.id
                ));
                continue;
            }
            if anchor_kind_count > 1 {
                problems.push(format!(
                    "rubric item '{}': each anchor must specify only one of transcript_regex, utterance_pair, or event",
                    item.id
                ));
                continue;
            }
            if let Some(pattern) = &anchor.transcript_regex {
                if pattern.trim().is_empty() {
                    problems.push(format!(
                        "rubric item '{}': transcript_regex must not be empty",
                        item.id
                    ));
                } else {
                    match Regex::new(pattern) {
                        Err(err) => problems.push(format!(
                            "rubric item '{}': invalid transcript_regex: {err}",
                            item.id
                        )),
                        Ok(regex) if matches_zero_width(pattern, &regex) => problems.push(format!(
                            "rubric item '{}': transcript_regex must not match empty or zero-width text",
                            item.id
                        )),
                        Ok(_) => {}
                    }
                }
            }
            if let Some(event_name) = &anchor.event
                && event_name.trim().is_empty()
            {
                problems.push(format!(
                    "rubric item '{}': event anchor name must not be empty",
                    item.id
                ));
            }
            if let Some(pair) = &anchor.utterance_pair {
                match parse_utterance_pair(pair) {
                    Ok(parsed) => {
                        for fact_id in [parsed.caller_fact_id, parsed.trainee_fact_id] {
                            match facts_by_id.get(fact_id) {
                                None => problems.push(format!(
                                    "rubric item '{}': utterance_pair references unknown fact '{fact_id}'",
                                    item.id
                                )),
                                Some(fact) if fact.verifiable == Some(false) => {
                                    problems.push(format!(
                                        "rubric item '{}': utterance_pair targets fact '{fact_id}' which is marked verifiable: false",
                                        item.id
                                    ));
                                }
                                Some(_) => {}
                            }
                        }
                    }
                    Err(err) => {
                        problems.push(format!("rubric item '{}': {err}", item.id));
                    }
                }
            }
        }
    }

    problems
}

/// Detect whether a regex can produce a zero-width match at any position.
///
/// Rust's `regex` engine has no lookarounds or backreferences, so any zero-width
/// match on a non-empty string must come from a zero-width path guarded by
/// boundary/line assertions (`\b`, `\B`, `\A`, `\z`, `^`, `$`). Relaxing those
/// assertions outside character classes and testing `is_match("")` detects every
/// zero-width branch structurally without relying on fixed probe strings.
fn matches_zero_width(pattern: &str, regex: &Regex) -> bool {
    if regex.is_match("") {
        return true;
    }
    let stripped = strip_zero_width_assertions(pattern);
    Regex::new(&stripped).is_ok_and(|relaxed| relaxed.is_match(""))
}

fn strip_zero_width_assertions(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let mut i = 0usize;
    let mut class_depth = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' {
            if i + 1 < chars.len() {
                let next = chars[i + 1];
                if class_depth == 0 && matches!(next, 'b' | 'B' | 'A' | 'z' | '<' | '>') {
                    i += 2;
                    // Handle Unicode boundary syntax like \b{start}, \b{end-half}.
                    if next == 'b' && i < chars.len() && chars[i] == '{' {
                        while i < chars.len() && chars[i] != '}' {
                            i += 1;
                        }
                        if i < chars.len() {
                            i += 1;
                        }
                    }
                    out.push_str("(?:)");
                    continue;
                }
                out.push(ch);
                out.push(next);
                i += 2;
                continue;
            }
            out.push(ch);
            i += 1;
            continue;
        }

        if ch == '[' {
            class_depth += 1;
            out.push(ch);
            i += 1;
            // Leading `]` or `^]` inside a character class is literal, not closing.
            if i < chars.len() && chars[i] == '^' {
                out.push(chars[i]);
                i += 1;
            }
            if i < chars.len() && chars[i] == ']' {
                out.push(chars[i]);
                i += 1;
            }
            continue;
        }

        if ch == ']' && class_depth > 0 {
            class_depth -= 1;
            out.push(ch);
            i += 1;
            continue;
        }

        if class_depth == 0 && matches!(ch, '^' | '$') {
            out.push_str("(?:)");
            i += 1;
            continue;
        }

        out.push(ch);
        i += 1;
    }

    out
}

fn content_policy(scenario: &Scenario) -> Vec<String> {
    let mut warnings = Vec::new();
    let ten_digit = ten_digit_phone();
    let seven_digit = seven_digit_phone();

    for fact in &scenario.facts {
        let text = fact.value_text();
        for captures in ten_digit.captures_iter(&text) {
            warnings.push(format!(
                "fact '{}': phone-like value '{}' is not synthetic; public content must use 555-01xx numbers",
                fact.id,
                captures.get(0).map(|m| m.as_str()).unwrap_or_default()
            ));
        }
        for captures in seven_digit.captures_iter(&text) {
            let whole = captures.get(0).map(|m| m.as_str()).unwrap_or_default();
            let area = captures.get(1).map(|m| m.as_str()).unwrap_or_default();
            let rest = captures.get(2).map(|m| m.as_str()).unwrap_or_default();
            let synthetic = area == "555" && rest.starts_with("01");
            if !synthetic {
                warnings.push(format!(
                    "fact '{}': phone-like value '{whole}' is not synthetic; public content must use 555-01xx numbers",
                    fact.id
                ));
            }
        }
    }

    warnings
}

fn ten_digit_phone() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(\d{3})[-.\s]?(\d{3})[-.\s]?(\d{4})\b").expect("phone regex"))
}

fn seven_digit_phone() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(\d{3})[-.\s](\d{4})\b").expect("phone regex"))
}

#[cfg(test)]
mod parser_limit_tests {
    use super::parse_yaml_limited;

    #[test]
    fn rejects_very_deep_yaml() {
        let yaml = format!("value: {}1{}", "[".repeat(80), "]".repeat(80));
        assert!(parse_yaml_limited::<serde_json::Value>(&yaml).is_err());
    }

    #[test]
    fn rejects_alias_amplification() {
        let mut yaml = String::from("a: &a [x, x, x, x, x, x, x, x]\n");
        let mut previous = "a".to_string();
        for index in 0..8 {
            let name = format!("n{index}");
            let aliases = (0..10)
                .map(|_| format!("*{previous}"))
                .collect::<Vec<_>>()
                .join(", ");
            yaml.push_str(&format!("{name}: &{name} [{aliases}]\n"));
            previous = name;
        }
        assert!(parse_yaml_limited::<serde_json::Value>(&yaml).is_err());
    }

    #[test]
    fn accepts_small_structured_yaml() {
        let value: serde_json::Value =
            parse_yaml_limited("name: test\nitems: [one, two]\n").expect("small yaml");
        assert_eq!(value["name"], "test");
    }
}
