use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::scenario::{FORMAT_VERSION, Scenario};
use crate::session::{Session, SessionItem, Speaker};

fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Record {
    Header {
        format_version: String,
        scenario_id: String,
        scenario_version: String,
        mode: String,
        started_at: String,
    },
    Utterance {
        id: String,
        speaker: Speaker,
        text: String,
        t_ms: u64,
        #[serde(default)]
        fact_ids: Vec<String>,
    },
    Event {
        name: String,
        #[serde(default, skip_serializing_if = "is_zero")]
        t_ms: u64,
    },
    Latency {
        stage: String,
        ms: u64,
    },
    Cost {
        stt_usd: f64,
        llm_usd: f64,
        tts_usd: f64,
        #[serde(default)]
        unpriced_usage: bool,
    },
    Counters {
        drift_rejections: u32,
        adapter_failures: u32,
    },
    End,
}

#[derive(Debug, thiserror::Error)]
pub enum EventLogError {
    #[error("bad JSONL at line {line}: {source}")]
    Json {
        line: usize,
        source: serde_json::Error,
    },
    #[error("event log missing header")]
    MissingHeader,
    #[error("event log record before header")]
    RecordBeforeHeader,
    #[error("event log missing end marker")]
    MissingEnd,
}

pub fn to_jsonl(session: &Session, scenario: &Scenario) -> String {
    let mut lines = Vec::new();
    lines.push(
        serde_json::to_string(&Record::Header {
            format_version: FORMAT_VERSION.to_string(),
            scenario_id: scenario.id.clone(),
            scenario_version: scenario.version.clone(),
            mode: session.mode.clone(),
            started_at: session.started_at.clone(),
        })
        .expect("header serializes"),
    );

    for item in &session.items {
        let record = match item {
            SessionItem::Utterance(utterance) => Record::Utterance {
                id: utterance.id.clone(),
                speaker: utterance.speaker,
                text: utterance.text.clone(),
                t_ms: utterance.t_ms,
                fact_ids: utterance.fact_ids.clone(),
            },
            SessionItem::Event { name, t_ms } => Record::Event {
                name: name.clone(),
                t_ms: *t_ms,
            },
            SessionItem::Latency(latency) => Record::Latency {
                stage: latency.stage.clone(),
                ms: latency.ms,
            },
        };
        lines.push(serde_json::to_string(&record).expect("record serializes"));
    }

    if session.cost.is_nonzero() {
        lines.push(
            serde_json::to_string(&Record::Cost {
                stt_usd: session.cost.stt_usd,
                llm_usd: session.cost.llm_usd,
                tts_usd: session.cost.tts_usd,
                unpriced_usage: session.cost.unpriced_usage,
            })
            .expect("cost serializes"),
        );
    }
    if session.drift_rejections > 0 || session.adapter_failures > 0 {
        lines.push(
            serde_json::to_string(&Record::Counters {
                drift_rejections: session.drift_rejections,
                adapter_failures: session.adapter_failures,
            })
            .expect("counters serialize"),
        );
    }

    lines.push(serde_json::to_string(&Record::End).expect("end serializes"));
    let mut log = lines.join("\n");
    log.push('\n');
    log
}

pub fn session_id(log_jsonl: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(log_jsonl.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn replay(jsonl: &str) -> Result<Session, EventLogError> {
    let mut session: Option<Session> = None;
    let mut saw_end = false;

    for (index, line) in jsonl.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let record: Record = serde_json::from_str(line).map_err(|source| EventLogError::Json {
            line: index + 1,
            source,
        })?;

        match record {
            Record::Header {
                format_version: _,
                scenario_id,
                scenario_version,
                mode,
                started_at,
            } => {
                session = Some(Session::from_parts(
                    scenario_id,
                    scenario_version,
                    mode,
                    started_at,
                ));
            }
            Record::Utterance {
                id,
                speaker,
                text,
                t_ms,
                fact_ids,
            } => {
                let session = session.as_mut().ok_or(EventLogError::RecordBeforeHeader)?;
                session.push_utterance(crate::session::Utterance {
                    id,
                    speaker,
                    text,
                    t_ms,
                    fact_ids,
                });
            }
            Record::Event { name, t_ms } => {
                let session = session.as_mut().ok_or(EventLogError::RecordBeforeHeader)?;
                session.add_event_at(name, t_ms);
            }
            Record::Latency { stage, ms } => {
                let session = session.as_mut().ok_or(EventLogError::RecordBeforeHeader)?;
                session.add_latency(stage, ms);
            }
            Record::Cost {
                stt_usd,
                llm_usd,
                tts_usd,
                unpriced_usage,
            } => {
                let session = session.as_mut().ok_or(EventLogError::RecordBeforeHeader)?;
                session.cost.add_stt(stt_usd);
                session.cost.add_llm(llm_usd);
                session.cost.add_tts(tts_usd);
                if unpriced_usage {
                    session.cost.mark_unpriced();
                }
            }
            Record::Counters {
                drift_rejections,
                adapter_failures,
            } => {
                let session = session.as_mut().ok_or(EventLogError::RecordBeforeHeader)?;
                session.drift_rejections = drift_rejections;
                session.adapter_failures = adapter_failures;
            }
            Record::End => saw_end = true,
        }
    }

    if !saw_end {
        return Err(EventLogError::MissingEnd);
    }

    session.ok_or(EventLogError::MissingHeader)
}
