use serde::{Deserialize, Serialize};

use crate::scoring::{Evaluation, ItemStatus};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HumanOverride {
    pub item_id: String,
    pub result: ItemStatus,
    pub by: String,
    pub at: String,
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

/// Apply a human override to a rubric item. Retains `machine_result` untouched
/// so blind human-vs-machine agreement remains unpolluted, and recomputes
/// `critical_failures` and `overall` from the effective item results.
pub fn apply_override(evaluation: &mut Evaluation, entry: HumanOverride) -> Result<(), String> {
    if entry.result == ItemStatus::NeedsHuman {
        return Err("override result must be 'pass' or 'fail'".to_string());
    }
    if entry.by.trim().is_empty() {
        return Err("override 'by' reviewer name must not be empty".to_string());
    }
    let Some(item) = evaluation
        .items
        .iter_mut()
        .find(|item| item.id == entry.item_id)
    else {
        return Err(format!("unknown rubric item '{}'", entry.item_id));
    };

    item.result = entry.result;
    item.overridden_by = Some(entry.by.clone());

    evaluation
        .human_overrides
        .retain(|existing| existing.item_id != entry.item_id);
    evaluation.human_overrides.push(entry);

    evaluation.critical_failures = evaluation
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

    evaluation.overall = if evaluation.critical_failures.is_empty() {
        ItemStatus::Pass
    } else {
        ItemStatus::Fail
    };

    Ok(())
}

/// Compare deterministic machine item results against a blind human grade.
pub fn compute_agreement(
    evaluation: &Evaluation,
    blind: &BlindGrade,
) -> Result<AgreementSummary, String> {
    if blind.grader.trim().is_empty() {
        return Err("grader name must not be empty".to_string());
    }
    if blind.items.is_empty() {
        return Err("blind grade must include at least one item".to_string());
    }

    let mut seen = std::collections::BTreeSet::new();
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
