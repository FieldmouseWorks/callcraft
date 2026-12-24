use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::report::Report;
use crate::scoring::{Evaluation, ItemStatus};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HumanOverride {
    pub item_id: String,
    pub result: ItemStatus,
    pub by: String,
    pub at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlindItemGrade {
    pub item_id: String,
    pub result: ItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlindGrade {
    pub grader: String,
    pub graded_at: String,
    pub items: Vec<BlindItemGrade>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemDisagreement {
    pub item_id: String,
    pub critical: bool,
    pub machine: ItemStatus,
    pub human: ItemStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgreementSummary {
    pub comparable_items: usize,
    pub agreed_items: usize,
    pub agreement_rate: f64,
    pub critical_comparable: usize,
    pub critical_agreed: usize,
    pub critical_all_agree: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disagreements: Vec<ItemDisagreement>,
}

/// Apply a human override to a report's evaluation.
///
/// Retains `machine_result` untouched so blind human-vs-machine agreement
/// remains unpolluted. Requires a non-empty reviewer, a non-empty observation
/// note, and for positive (`pass`) overrides requires observable evidence in
/// the report's transcript or recorded events.
pub fn apply_override(report: &mut Report, mut entry: HumanOverride) -> Result<(), String> {
    if entry.result == ItemStatus::NeedsHuman {
        return Err("override result must be 'pass' or 'fail'".to_string());
    }
    if entry.by.trim().is_empty() {
        return Err("override 'by' reviewer name must not be empty".to_string());
    }
    let note = entry
        .note
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    if note.is_none() {
        return Err("override requires a non-empty observation note".to_string());
    }

    let valid_evidence: BTreeSet<String> = report
        .transcript
        .iter()
        .map(|utterance| utterance.id.clone())
        .chain(report.events.iter().map(|event| format!("event:{event}")))
        .collect();

    let mut normalized_evidence = Vec::new();
    for raw in &entry.evidence {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !valid_evidence.contains(trimmed) {
            return Err(format!(
                "override evidence '{trimmed}' is not present in this session's transcript or recorded events"
            ));
        }
        if !normalized_evidence
            .iter()
            .any(|existing| existing == trimmed)
        {
            normalized_evidence.push(trimmed.to_string());
        }
    }
    entry.evidence = normalized_evidence;

    let Some(item) = report
        .evaluation
        .items
        .iter_mut()
        .find(|item| item.id == entry.item_id)
    else {
        return Err(format!("unknown rubric item '{}'", entry.item_id));
    };

    if entry.result == ItemStatus::Pass && entry.evidence.is_empty() && item.evidence.is_empty() {
        return Err(
            "positive override requires observable evidence (cite transcript utterance id(s) or recorded event(s))"
                .to_string(),
        );
    }

    for ev in &entry.evidence {
        if !item.evidence.contains(ev) {
            item.evidence.push(ev.clone());
        }
    }

    item.result = entry.result;
    item.overridden_by = Some(entry.by.clone());

    // Keep human_overrides as an append-only audit trail so prior overrides
    // and their cited evidence retain full provenance.
    report.evaluation.human_overrides.push(entry);

    report.evaluation.critical_failures = report
        .evaluation
        .items
        .iter()
        .filter(|item| {
            item.critical
                && (item.result == ItemStatus::Fail
                    || (item.result == ItemStatus::NeedsHuman
                        && item.machine_result == ItemStatus::Fail))
        })
        .map(|item| item.id.clone())
        .collect();

    report.evaluation.overall = if report.evaluation.critical_failures.is_empty() {
        ItemStatus::Pass
    } else {
        ItemStatus::Fail
    };

    Ok(())
}

/// Compare deterministic machine item results against a complete blind human grade.
pub fn compute_agreement(
    evaluation: &Evaluation,
    blind: &BlindGrade,
) -> Result<AgreementSummary, String> {
    if blind.grader.trim().is_empty() {
        return Err("grader name must not be empty".to_string());
    }
    if blind.items.is_empty() {
        return Err("blind grade must include every rubric item".to_string());
    }

    let mut seen = BTreeSet::new();
    let mut comparable_items = 0usize;
    let mut agreed_items = 0usize;
    let mut critical_comparable = 0usize;
    let mut critical_agreed = 0usize;
    let mut disagreements = Vec::new();

    for grade in &blind.items {
        if grade.result == ItemStatus::NeedsHuman {
            return Err(format!(
                "blind grade for '{}' must be 'pass' or 'fail'",
                grade.item_id
            ));
        }
        if !seen.insert(grade.item_id.as_str()) {
            return Err(format!(
                "duplicate blind grade for rubric item '{}'",
                grade.item_id
            ));
        }
        let Some(item) = evaluation
            .items
            .iter()
            .find(|item| item.id == grade.item_id)
        else {
            return Err(format!("unknown rubric item '{}'", grade.item_id));
        };

        comparable_items += 1;
        let agrees = item.machine_result == grade.result;
        if agrees {
            agreed_items += 1;
        } else {
            disagreements.push(ItemDisagreement {
                item_id: item.id.clone(),
                critical: item.critical,
                machine: item.machine_result,
                human: grade.result,
            });
        }
        if item.critical {
            critical_comparable += 1;
            if agrees {
                critical_agreed += 1;
            }
        }
    }

    let missing: Vec<&str> = evaluation
        .items
        .iter()
        .map(|item| item.id.as_str())
        .filter(|id| !seen.contains(id))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "blind grade is incomplete; missing rubric item(s): {}",
            missing.join(", ")
        ));
    }

    let agreement_rate = if comparable_items == 0 {
        0.0
    } else {
        ((agreed_items as f64 / comparable_items as f64) * 10_000.0).round() / 10_000.0
    };

    Ok(AgreementSummary {
        comparable_items,
        agreed_items,
        agreement_rate,
        critical_comparable,
        critical_agreed,
        critical_all_agree: critical_agreed == critical_comparable,
        disagreements,
    })
}
