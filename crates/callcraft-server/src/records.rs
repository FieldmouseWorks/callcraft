//! Local session record persistence.
//!
//! Stores finished evaluation reports (transcript + scoring + human overrides +
//! blind human grades) as JSON files under the OS local-data directory. Audio is
//! never stored; files never leave the local machine.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use callcraft_core::report::Report;
use callcraft_core::scoring::ItemStatus;

#[derive(Debug, Clone)]
pub struct RecordStore {
    root: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecordSummary {
    pub session_id: String,
    pub scenario_id: String,
    pub scenario_version: String,
    pub trainee_label: Option<String>,
    pub mode: String,
    pub started_at: String,
    pub approval: String,
    pub overall: ItemStatus,
    pub override_count: usize,
    pub has_blind_grade: bool,
    pub agreement_rate: Option<f64>,
    pub critical_all_agree: Option<bool>,
    pub total_usd: f64,
    pub p50_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PilotMetrics {
    pub total_sessions: usize,
    pub blind_graded_sessions: usize,
    pub overall_agreement_rate: Option<f64>,
    pub critical_all_agree: Option<bool>,
    pub avg_cost_usd: f64,
    pub p50_latency_ms: Option<u64>,
}

impl RecordStore {
    pub fn from_env() -> Self {
        let root = env::var("CALLCRAFT_SESSIONS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| default_sessions_dir());
        Self { root }
    }

    pub fn with_dir(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn save(&self, report: &Report) -> Result<(), String> {
        validate_session_id(&report.session_id)?;
        fs::create_dir_all(&self.root).map_err(|error| format!("sessions directory: {error}"))?;
        let path = self.record_path(&report.session_id)?;
        let temp = self
            .root
            .join(format!("{}.report.json.tmp", report.session_id));
        let json = serde_json::to_string_pretty(report)
            .map_err(|error| format!("report serialize: {error}"))?;
        fs::write(&temp, format!("{json}\n")).map_err(|error| format!("record write: {error}"))?;
        set_private_permissions(&temp)?;
        fs::rename(&temp, &path).map_err(|error| format!("record replace: {error}"))
    }

    pub fn load(&self, session_id: &str) -> Result<Report, String> {
        let path = self.record_path(session_id)?;
        let text = fs::read_to_string(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "session record not found".to_string()
            } else {
                format!("record read: {error}")
            }
        })?;
        serde_json::from_str(&text).map_err(|error| format!("record parse: {error}"))
    }

    pub fn delete(&self, session_id: &str) -> Result<(), String> {
        let path = self.record_path(session_id)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err("session record not found".to_string())
            }
            Err(error) => Err(format!("record delete: {error}")),
        }
    }

    pub fn list_reports(&self) -> Result<Vec<Report>, String> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let entries =
            fs::read_dir(&self.root).map_err(|error| format!("sessions read: {error}"))?;
        let mut reports = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !name.ends_with(".report.json") {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&path)
                && let Ok(report) = serde_json::from_str::<Report>(&text)
            {
                reports.push(report);
            }
        }
        reports.sort_by(|left, right| {
            right
                .started_at
                .cmp(&left.started_at)
                .then_with(|| left.session_id.cmp(&right.session_id))
        });
        Ok(reports)
    }

    fn record_path(&self, session_id: &str) -> Result<PathBuf, String> {
        validate_session_id(session_id)?;
        Ok(self.root.join(format!("{session_id}.report.json")))
    }
}

pub fn summarize(report: &Report) -> RecordSummary {
    RecordSummary {
        session_id: report.session_id.clone(),
        scenario_id: report.scenario_id.clone(),
        scenario_version: report.scenario_version.clone(),
        trainee_label: report.trainee_label.clone(),
        mode: report.mode.clone(),
        started_at: report.started_at.clone(),
        approval: report.approval.clone(),
        overall: report.evaluation.overall,
        override_count: report.evaluation.human_overrides.len(),
        has_blind_grade: report.blind_grade.is_some(),
        agreement_rate: report.agreement.as_ref().map(|a| a.agreement_rate),
        critical_all_agree: report.agreement.as_ref().map(|a| a.critical_all_agree),
        total_usd: report.cost.total_usd,
        p50_ms: report.latency_ms.p50_ms,
    }
}

pub fn pilot_metrics(reports: &[Report]) -> PilotMetrics {
    let total_sessions = reports.len();
    let mut blind_graded_sessions = 0usize;
    let mut total_comparable = 0usize;
    let mut total_agreed = 0usize;
    let mut all_critical_agree = true;
    let mut any_critical_compared = false;
    let mut total_cost = 0.0f64;
    let mut latencies = Vec::new();

    for report in reports {
        total_cost += report.cost.total_usd;
        for stage in &report.stages {
            latencies.push(stage.ms);
        }
        if let Some(agreement) = &report.agreement {
            blind_graded_sessions += 1;
            total_comparable += agreement.comparable_items;
            total_agreed += agreement.agreed_items;
            if agreement.critical_comparable > 0 {
                any_critical_compared = true;
                all_critical_agree &= agreement.critical_all_agree;
            }
        }
    }

    let overall_agreement_rate = if total_comparable > 0 {
        Some(((total_agreed as f64 / total_comparable as f64) * 10_000.0).round() / 10_000.0)
    } else {
        None
    };
    let avg_cost_usd = if total_sessions > 0 {
        ((total_cost / total_sessions as f64) * 1_000_000.0).round() / 1_000_000.0
    } else {
        0.0
    };
    latencies.sort_unstable();
    let p50_latency_ms = if latencies.is_empty() {
        None
    } else {
        let index = ((latencies.len() - 1) as f64 * 0.50).round() as usize;
        latencies.get(index).copied()
    };

    PilotMetrics {
        total_sessions,
        blind_graded_sessions,
        overall_agreement_rate,
        critical_all_agree: any_critical_compared.then_some(all_critical_agree),
        avg_cost_usd,
        p50_latency_ms,
    }
}

pub fn validate_session_id(id: &str) -> Result<(), String> {
    let ok = (8..=64).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-');
    if !ok {
        return Err("invalid session id".to_string());
    }
    Ok(())
}

fn default_sessions_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Ok(local) = env::var("LOCALAPPDATA") {
        return PathBuf::from(local).join("callcraft").join("sessions");
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("callcraft")
            .join("sessions");
    }
    if let Ok(xdg) = env::var("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("callcraft").join("sessions");
    }
    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("callcraft")
            .join("sessions");
    }
    PathBuf::from(".callcraft").join("sessions")
}

#[cfg(unix)]
fn set_private_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("record permissions: {error}"))
}

#[cfg(not(unix))]
fn set_private_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal_session_ids() {
        assert!(validate_session_id("../etc/passwd").is_err());
        assert!(validate_session_id("short").is_err());
        assert!(validate_session_id("a1b2c3d4e5f60708").is_ok());
    }
}
