//! Local session record persistence.
//!
//! Stores finished evaluation reports (transcript + scoring + human overrides +
//! blind human grades) as JSON files under the OS local-data directory. Audio is
//! never stored; files never leave the local machine.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;

use callcraft_core::report::{Report, end_to_end_latencies_ms};
use callcraft_core::scoring::ItemStatus;

#[derive(Debug, Clone)]
pub struct RecordStore {
    root: PathBuf,
    lock: Arc<Mutex<()>>,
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
    pub overall: Option<ItemStatus>,
    pub override_count: usize,
    pub has_blind_grade: bool,
    pub agreement_rate: Option<f64>,
    pub critical_all_agree: Option<bool>,
    pub total_usd: f64,
    pub unpriced_usage: bool,
    pub p50_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PilotMetrics {
    pub total_sessions: usize,
    pub voice_sessions: usize,
    pub text_sessions: usize,
    pub blind_graded_sessions: usize,
    pub overall_agreement_rate: Option<f64>,
    pub critical_all_agree: Option<bool>,
    pub avg_cost_usd: f64,
    pub unpriced_sessions: usize,
    pub voice_p50_latency_ms: Option<u64>,
    pub text_p50_latency_ms: Option<u64>,
}

impl RecordStore {
    pub fn from_env() -> Self {
        let root = env::var("CALLCRAFT_SESSIONS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| default_sessions_dir());
        Self::with_dir(root)
    }

    pub fn with_dir(root: PathBuf) -> Self {
        Self {
            root,
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn save(&self, report: &Report) -> Result<(), String> {
        let _guard = self.lock.lock().expect("records lock");
        self.save_locked(report)
    }

    pub fn load(&self, session_id: &str) -> Result<Report, String> {
        let _guard = self.lock.lock().expect("records lock");
        self.load_locked(session_id)
    }

    /// Atomically load, mutate, and persist a record under the store mutex so
    /// concurrent override / blind-grade requests cannot overwrite each other.
    pub fn update<F>(&self, session_id: &str, mutate: F) -> Result<Report, String>
    where
        F: FnOnce(&mut Report) -> Result<(), String>,
    {
        let _guard = self.lock.lock().expect("records lock");
        let mut report = self.load_locked(session_id)?;
        mutate(&mut report)?;
        self.save_locked(&report)?;
        Ok(report)
    }

    pub fn delete(&self, session_id: &str) -> Result<(), String> {
        let _guard = self.lock.lock().expect("records lock");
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
        let _guard = self.lock.lock().expect("records lock");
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

    fn save_locked(&self, report: &Report) -> Result<(), String> {
        validate_session_id(&report.session_id)?;
        ensure_private_dir(&self.root)?;
        let path = self.record_path(&report.session_id)?;
        let temp = self.root.join(format!(
            ".{}.{}.tmp",
            report.session_id,
            uuid::Uuid::new_v4()
        ));
        let json = serde_json::to_string_pretty(report)
            .map_err(|error| format!("report serialize: {error}"))?;

        let write_result = (|| -> Result<(), String> {
            let mut file = create_private_exclusive(&temp)?;
            file.write_all(json.as_bytes())
                .and_then(|()| file.write_all(b"\n"))
                .and_then(|()| file.sync_all())
                .map_err(|error| format!("record write: {error}"))?;
            Ok(())
        })();

        if let Err(error) = write_result {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }

        if let Err(error) = fs::rename(&temp, &path) {
            let _ = fs::remove_file(&temp);
            return Err(format!("record replace: {error}"));
        }
        Ok(())
    }

    fn load_locked(&self, session_id: &str) -> Result<Report, String> {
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

    fn record_path(&self, session_id: &str) -> Result<PathBuf, String> {
        validate_session_id(session_id)?;
        Ok(self.root.join(format!("{session_id}.report.json")))
    }
}

/// Summarize a saved report for the library list. Omits `overall` when the
/// session has not yet been blind-graded so trainers can grade without bias.
pub fn summarize(report: &Report) -> RecordSummary {
    let has_blind_grade = report.blind_grade.is_some();
    RecordSummary {
        session_id: report.session_id.clone(),
        scenario_id: report.scenario_id.clone(),
        scenario_version: report.scenario_version.clone(),
        trainee_label: report.trainee_label.clone(),
        mode: report.mode.clone(),
        started_at: report.started_at.clone(),
        approval: report.approval.clone(),
        overall: has_blind_grade.then_some(report.evaluation.overall),
        override_count: report.evaluation.human_overrides.len(),
        has_blind_grade,
        agreement_rate: report.agreement.as_ref().map(|a| a.agreement_rate),
        critical_all_agree: report.agreement.as_ref().map(|a| a.critical_all_agree),
        total_usd: report.cost.total_usd,
        unpriced_usage: report.cost.unpriced_usage,
        p50_ms: report.latency_ms.p50_ms,
    }
}

pub fn pilot_metrics(reports: &[Report]) -> PilotMetrics {
    let total_sessions = reports.len();
    let mut voice_sessions = 0usize;
    let mut text_sessions = 0usize;
    let mut blind_graded_sessions = 0usize;
    let mut total_comparable = 0usize;
    let mut total_agreed = 0usize;
    let mut all_critical_agree = true;
    let mut any_critical_compared = false;
    let mut total_cost = 0.0f64;
    let mut unpriced_sessions = 0usize;
    let mut voice_latencies = Vec::new();
    let mut text_latencies = Vec::new();

    for report in reports {
        total_cost += report.cost.total_usd;
        if report.cost.unpriced_usage {
            unpriced_sessions += 1;
        }
        let has_voice_stage = report
            .stages
            .iter()
            .any(|stage| matches!(stage.stage.as_str(), "voice_roundtrip" | "stt" | "tts"));
        if has_voice_stage {
            voice_sessions += 1;
            voice_latencies.extend(
                report
                    .stages
                    .iter()
                    .filter(|stage| stage.stage == "voice_roundtrip")
                    .map(|stage| stage.ms),
            );
        } else {
            text_sessions += 1;
            text_latencies.extend(end_to_end_latencies_ms(&report.stages));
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

    PilotMetrics {
        total_sessions,
        voice_sessions,
        text_sessions,
        blind_graded_sessions,
        overall_agreement_rate,
        critical_all_agree: any_critical_compared.then_some(all_critical_agree),
        avg_cost_usd,
        unpriced_sessions,
        voice_p50_latency_ms: median_ms(&mut voice_latencies),
        text_p50_latency_ms: median_ms(&mut text_latencies),
    }
}

fn median_ms(values: &mut [u64]) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let index = ((values.len() - 1) as f64 * 0.50).round() as usize;
    values.get(index).copied()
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
fn ensure_private_dir(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if !path.exists() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .map_err(|error| format!("sessions directory: {error}"))?;
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("sessions directory permissions: {error}"))
}

#[cfg(not(unix))]
fn ensure_private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|error| format!("sessions directory: {error}"))
}

#[cfg(unix)]
fn create_private_exclusive(path: &Path) -> Result<fs::File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| format!("record create: {error}"))
}

#[cfg(not(unix))]
fn create_private_exclusive(path: &Path) -> Result<fs::File, String> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("record create: {error}"))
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

    #[test]
    fn failed_stt_session_does_not_contaminate_text_latency() {
        let scenario = callcraft_core::validate::validate_yaml(
            include_str!("../../../examples/chest-pain-001.scenario.yaml"),
            true,
        )
        .expect("example")
        .scenario;
        let mut session =
            callcraft_core::session::Session::new(&scenario, "api", "2026-12-23T00:00:00Z".into());
        session.add_latency("stt".into(), 950);
        let log = callcraft_core::to_jsonl(&session, &scenario);
        let report = callcraft_core::report::build(
            &scenario,
            &session,
            callcraft_core::scoring::evaluate(&scenario, &session),
            &log,
            &callcraft_core::report::RunContext::direct("sha"),
        );
        assert!(report.latency_ms.p50_ms.is_none());

        let metrics = pilot_metrics(&[report]);
        assert_eq!(metrics.voice_sessions, 1);
        assert_eq!(metrics.text_sessions, 0);
        assert!(metrics.voice_p50_latency_ms.is_none());
        assert!(metrics.text_p50_latency_ms.is_none());
    }
}
