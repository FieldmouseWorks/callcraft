use serde::{Deserialize, Serialize};

use crate::eventlog::session_id;
use crate::grading::{AgreementSummary, BlindGrade};
use crate::scenario::{FORMAT_VERSION, Scenario};
use crate::scoring::Evaluation;
use crate::session::{RecordedEvent, Session, StageLatency, Utterance};

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Cost {
    pub stt_usd: f64,
    pub llm_usd: f64,
    pub tts_usd: f64,
    pub total_usd: f64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub unpriced_usage: bool,
}

impl Cost {
    pub fn add_stt(&mut self, usd: f64) {
        self.stt_usd = round_usd(self.stt_usd + usd.max(0.0));
        self.recompute_total();
    }

    pub fn add_llm(&mut self, usd: f64) {
        self.llm_usd = round_usd(self.llm_usd + usd.max(0.0));
        self.recompute_total();
    }

    pub fn add_tts(&mut self, usd: f64) {
        self.tts_usd = round_usd(self.tts_usd + usd.max(0.0));
        self.recompute_total();
    }

    pub fn mark_unpriced(&mut self) {
        self.unpriced_usage = true;
    }

    pub fn is_nonzero(&self) -> bool {
        self.stt_usd > 0.0
            || self.llm_usd > 0.0
            || self.tts_usd > 0.0
            || self.total_usd > 0.0
            || self.unpriced_usage
    }

    fn recompute_total(&mut self) {
        self.total_usd = round_usd(self.stt_usd + self.llm_usd + self.tts_usd);
    }
}

fn round_usd(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Latency {
    pub p50_ms: Option<u64>,
    pub p95_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunContext {
    pub scenario_sha256: String,
    pub pack_id: Option<String>,
    pub pack_version: Option<String>,
    pub approval: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trainee_label: Option<String>,
}

impl RunContext {
    pub fn direct(scenario_sha256: impl Into<String>) -> Self {
        Self {
            scenario_sha256: scenario_sha256.into(),
            pack_id: None,
            pack_version: None,
            approval: "none".to_string(),
            trainee_label: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub format_version: String,
    pub scenario_id: String,
    pub scenario_version: String,
    pub scenario_sha256: String,
    pub pack_id: Option<String>,
    pub pack_version: Option<String>,
    pub approval: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trainee_label: Option<String>,
    pub session_id: String,
    pub mode: String,
    pub started_at: String,
    pub transcript: Vec<Utterance>,
    pub events: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub event_records: Vec<RecordedEvent>,
    pub evaluation: Evaluation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blind_grade: Option<BlindGrade>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreement: Option<AgreementSummary>,
    pub stages: Vec<StageLatency>,
    pub cost: Cost,
    pub latency_ms: Latency,
}

pub fn end_to_end_latencies_ms(stages: &[StageLatency]) -> Vec<u64> {
    let voice: Vec<u64> = stages
        .iter()
        .filter(|stage| stage.stage == "voice_roundtrip")
        .map(|stage| stage.ms)
        .collect();
    if !voice.is_empty() {
        return voice;
    }
    let has_voice_substage = stages
        .iter()
        .any(|stage| matches!(stage.stage.as_str(), "stt" | "tts"));
    if has_voice_substage {
        // Failed voice turns without a completed voice_roundtrip must not
        // report partial STT/TTS timings as end-to-end turn latency.
        return Vec::new();
    }
    stages
        .iter()
        .filter(|stage| stage.stage == "turn")
        .map(|stage| stage.ms)
        .collect()
}

pub fn build(
    scenario: &Scenario,
    session: &Session,
    evaluation: Evaluation,
    log_jsonl: &str,
    context: &RunContext,
) -> Report {
    let stages: Vec<StageLatency> = session.latencies().cloned().collect();
    let latencies = end_to_end_latencies_ms(&stages);

    Report {
        format_version: FORMAT_VERSION.to_string(),
        scenario_id: scenario.id.clone(),
        scenario_version: scenario.version.clone(),
        scenario_sha256: context.scenario_sha256.clone(),
        pack_id: context.pack_id.clone(),
        pack_version: context.pack_version.clone(),
        approval: context.approval.clone(),
        trainee_label: context.trainee_label.clone(),
        session_id: session_id(log_jsonl),
        mode: session.mode.clone(),
        started_at: session.started_at.clone(),
        transcript: session.transcript().cloned().collect(),
        events: session.events().map(str::to_string).collect(),
        event_records: session.recorded_events().collect(),
        evaluation,
        blind_grade: None,
        agreement: None,
        stages,
        cost: session.cost.clone(),
        latency_ms: Latency {
            p50_ms: percentile_ms(&latencies, 0.50),
            p95_ms: percentile_ms(&latencies, 0.95),
        },
    }
}

pub fn to_json(report: &Report) -> String {
    serde_json::to_string_pretty(report).expect("report serializes")
}

fn percentile_ms(values: &[u64], percentile: f64) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let index = ((sorted.len() - 1) as f64 * percentile).round() as usize;
    sorted.get(index).copied()
}
