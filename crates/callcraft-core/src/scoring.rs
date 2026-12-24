use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::grading::HumanOverride;
use crate::scenario::{Anchor, RubricItem, Scenario, parse_utterance_pair};
use crate::session::{Session, Speaker, Utterance};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Pass,
    Fail,
    NeedsHuman,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemResult {
    pub id: String,
    pub description: String,
    pub critical: bool,
    pub result: ItemStatus,
    /// The deterministic machine result, retained even when human review is
    /// required, so agreement with blind human grading can be computed.
    pub machine_result: ItemStatus,
    pub evidence: Vec<String>,
    pub human_review: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overridden_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evaluation {
    pub items: Vec<ItemResult>,
    pub critical_failures: Vec<String>,
    pub human_review_required: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub human_overrides: Vec<HumanOverride>,
    pub overall: ItemStatus,
    /// Rejections of caller output that was not backed by the fact base.
    pub drift_rejections: u32,
    /// Provider/response-shape failures that are not closed-world violations.
    pub adapter_failures: u32,
}

pub fn evaluate(scenario: &Scenario, session: &Session) -> Evaluation {
    let utterances: Vec<&Utterance> = session.transcript().collect();
    let mut items = Vec::with_capacity(scenario.rubric.items.len());

    for item in &scenario.rubric.items {
        let (machine_pass, evidence) = evaluate_item(item, scenario, session, &utterances);
        let human_review = item
            .human_review
            .as_ref()
            .map(|review| review.required())
            .unwrap_or(false);
        let machine_result = if machine_pass {
            ItemStatus::Pass
        } else {
            ItemStatus::Fail
        };
        let result = if human_review {
            ItemStatus::NeedsHuman
        } else {
            machine_result
        };

        items.push(ItemResult {
            id: item.id.clone(),
            description: item.description.clone(),
            critical: item.critical,
            result,
            machine_result,
            evidence,
            human_review,
            overridden_by: None,
        });
    }

    let critical_failures = items
        .iter()
        .filter(|item| item.critical && item.machine_result == ItemStatus::Fail)
        .map(|item| item.id.clone())
        .collect::<Vec<_>>();
    let human_review_required = items
        .iter()
        .filter(|item| item.human_review)
        .map(|item| item.id.clone())
        .collect::<Vec<_>>();
    let overall = if critical_failures.is_empty() {
        ItemStatus::Pass
    } else {
        ItemStatus::Fail
    };

    Evaluation {
        items,
        critical_failures,
        human_review_required,
        human_overrides: Vec::new(),
        overall,
        drift_rejections: session.drift_rejections,
        adapter_failures: session.adapter_failures,
    }
}

fn evaluate_item(
    item: &RubricItem,
    scenario: &Scenario,
    session: &Session,
    utterances: &[&Utterance],
) -> (bool, Vec<String>) {
    let Some(anchors) = &item.anchors else {
        return (false, Vec::new());
    };

    let mut groups_evaluated = 0usize;
    let mut passed = true;
    let mut evidence = Vec::new();

    if !anchors.any_of.is_empty() {
        groups_evaluated += 1;
        let mut any_passed = false;
        for anchor in &anchors.any_of {
            let (ok, mut found) = match_anchor(anchor, scenario, session, utterances);
            any_passed |= ok;
            evidence.append(&mut found);
        }
        passed &= any_passed;
    }

    if !anchors.all_of.is_empty() {
        groups_evaluated += 1;
        let mut all_passed = true;
        for anchor in &anchors.all_of {
            let (ok, mut found) = match_anchor(anchor, scenario, session, utterances);
            all_passed &= ok;
            evidence.append(&mut found);
        }
        passed &= all_passed;
    }

    if let Some(anchor) = anchors.direct_anchor() {
        groups_evaluated += 1;
        let (ok, mut found) = match_anchor(&anchor, scenario, session, utterances);
        passed &= ok;
        evidence.append(&mut found);
    }

    if groups_evaluated == 0 {
        return (false, Vec::new());
    }

    (passed, evidence)
}

fn match_anchor(
    anchor: &Anchor,
    scenario: &Scenario,
    session: &Session,
    utterances: &[&Utterance],
) -> (bool, Vec<String>) {
    if let Some(pattern) = &anchor.transcript_regex {
        if pattern.trim().is_empty() {
            return (false, Vec::new());
        }
        let Ok(regex) = Regex::new(pattern) else {
            return (false, Vec::new());
        };
        if regex.is_match("") {
            return (false, Vec::new());
        }
        let evidence = utterances
            .iter()
            .filter(|utterance| utterance.speaker == Speaker::Trainee)
            .filter(|utterance| regex.is_match(&utterance.text))
            .map(|utterance| utterance.id.clone())
            .collect::<Vec<_>>();
        return (!evidence.is_empty(), evidence);
    }

    if let Some(pair) = &anchor.utterance_pair {
        let Ok(parsed) = parse_utterance_pair(pair) else {
            return (false, Vec::new());
        };
        let Some(caller_fact) = scenario
            .facts
            .iter()
            .find(|fact| fact.id == parsed.caller_fact_id)
        else {
            return (false, Vec::new());
        };
        let Some(trainee_fact) = scenario
            .facts
            .iter()
            .find(|fact| fact.id == parsed.trainee_fact_id)
        else {
            return (false, Vec::new());
        };
        if caller_fact.verifiable == Some(false) || trainee_fact.verifiable == Some(false) {
            return (false, Vec::new());
        }
        let Some(disclosure_index) = utterances.iter().position(|utterance| {
            utterance.speaker == Speaker::Caller
                && utterance
                    .fact_ids
                    .iter()
                    .any(|id| id == parsed.caller_fact_id)
        }) else {
            return (false, Vec::new());
        };
        for utterance in utterances.iter().skip(disclosure_index + 1) {
            if utterance.speaker == Speaker::Trainee
                && value_in_utterance(&trainee_fact.value_text(), &utterance.text)
            {
                return (
                    true,
                    vec![
                        utterances[disclosure_index].id.clone(),
                        utterance.id.clone(),
                    ],
                );
            }
        }
        return (false, Vec::new());
    }

    if let Some(event) = &anchor.event {
        if event.trim().is_empty() {
            return (false, Vec::new());
        }
        let found = session.events().any(|recorded| recorded == event);
        return (
            found,
            if found {
                vec![format!("event:{event}")]
            } else {
                Vec::new()
            },
        );
    }

    (false, Vec::new())
}

fn value_in_utterance(value: &str, text: &str) -> bool {
    let value_digits: String = value.chars().filter(char::is_ascii_digit).collect();
    if value_digits.len() >= 7 {
        return phone_runs(text).iter().any(|run| run == &value_digits);
    }

    let all_tokens = tokens(value);
    if all_tokens.is_empty() {
        return false;
    }
    let normalized = normalize(text);

    // Filter out interchangeable unit/connector filler words when checking
    // multi-word addresses (e.g. "Apartment 4B" vs "Apt 4B"), while requiring
    // every significant token (including single-digit house numbers and street names).
    let significant: Vec<&String> = all_tokens
        .iter()
        .filter(|token| !is_filler_token(token))
        .collect();
    let required: Vec<&String> = if significant.is_empty() {
        all_tokens.iter().collect()
    } else {
        significant
    };

    required
        .iter()
        .all(|token| word_regex(token).is_match(&normalized))
}

fn phone_runs(text: &str) -> Vec<String> {
    let mut runs = Vec::new();
    let mut current = String::new();
    let mut in_run = false;

    for ch in text.chars() {
        if ch.is_ascii_digit() {
            current.push(ch);
            in_run = true;
        } else if in_run && matches!(ch, '-' | '.' | ' ' | '(' | ')') {
            // Allow standard phone separators inside a candidate phone run.
        } else if in_run {
            if current.len() >= 7 {
                runs.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            in_run = false;
        }
    }
    if in_run && current.len() >= 7 {
        runs.push(current);
    }
    runs
}

fn is_filler_token(token: &str) -> bool {
    matches!(
        token,
        "apt"
            | "apartment"
            | "unit"
            | "suite"
            | "ste"
            | "bldg"
            | "building"
            | "the"
            | "and"
            | "of"
            | "in"
            | "at"
            | "on"
    )
}

fn tokens(value: &str) -> Vec<String> {
    value
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| token.len() > 1 || token.chars().any(|c| c.is_ascii_digit()))
        .map(str::to_string)
        .collect()
}

fn word_regex(token: &str) -> Regex {
    Regex::new(&format!(r"\b{}\b", regex::escape(token))).expect("escaped token compiles")
}

fn normalize(text: &str) -> String {
    let lowered = text.to_lowercase();
    let cleaned: String = lowered
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}
