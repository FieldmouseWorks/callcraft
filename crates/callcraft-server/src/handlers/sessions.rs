use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;

use callcraft_core::pack::sha256_hex;
use callcraft_core::report;
use callcraft_core::report::RunContext;
use callcraft_core::scenario::Scenario;
use callcraft_core::session::{Session, Speaker, Utterance};
use callcraft_core::validate::Validated;
use callcraft_core::{CallerEngine, report::Report};

use crate::caller_llm;
use crate::cost;

use crate::auth::{TokenQuery, auth_guard, error_response};
use crate::util::now_iso;
use crate::{AppState, StoredSession};

const SESSION_TTL: Duration = Duration::from_secs(2 * 60 * 60);
const MAX_SESSIONS: usize = 64;

#[derive(Debug, Deserialize)]
pub(crate) struct TurnPayload {
    text: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct EventPayload {
    name: String,
}

#[derive(Debug, Serialize)]
struct ScenarioSummary {
    id: String,
    title: String,
    disclaimer: String,
}

#[derive(Debug, Serialize)]
struct SessionStateView {
    ok: bool,
    scenario: ScenarioSummary,
    transcript: Vec<Utterance>,
    events: Vec<String>,
    finished: bool,
}

fn summary(scenario: &Scenario) -> ScenarioSummary {
    ScenarioSummary {
        id: scenario.id.clone(),
        title: scenario.title.clone(),
        disclaimer: scenario.safety.disclaimer.clone(),
    }
}

fn collect_events(scenario: &Scenario) -> Vec<String> {
    let mut events = BTreeSet::new();
    for item in &scenario.rubric.items {
        if let Some(anchors) = &item.anchors {
            for anchor in anchors.all() {
                if let Some(event) = anchor.event {
                    events.insert(event);
                }
            }
        }
    }
    events.into_iter().collect()
}

fn prune(sessions: &mut HashMap<String, StoredSession>) {
    sessions.retain(|_, stored| stored.started.elapsed() < SESSION_TTL);
    while sessions.len() >= MAX_SESSIONS {
        let oldest = sessions
            .iter()
            .min_by_key(|(_, stored)| stored.started)
            .map(|(id, _)| id.clone());
        match oldest {
            Some(id) => {
                sessions.remove(&id);
            }
            None => break,
        }
    }
}

#[derive(Debug, Deserialize)]
struct StartRequest {
    #[serde(default)]
    pack_id: Option<String>,
    #[serde(default)]
    scenario_id: Option<String>,
    #[serde(default)]
    yaml: Option<String>,
    #[serde(default)]
    trainee_label: Option<String>,
}

fn sanitize_trainee_label(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(80).collect())
}

pub(crate) async fn create_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    body: Bytes,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }

    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));

    let (validated, source, run_context) = if is_json {
        let request: StartRequest = match serde_json::from_slice(&body) {
            Ok(request) => request,
            Err(error) => {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    &format!("session request JSON: {error}"),
                );
            }
        };
        let header_trainee = headers
            .get("x-callcraft-trainee")
            .and_then(|value| value.to_str().ok());
        let trainee_label =
            sanitize_trainee_label(request.trainee_label.as_deref().or(header_trainee));

        if let Some(yaml) = request.yaml {
            let validated = match callcraft_core::validate_yaml(&yaml, false) {
                Ok(validated) => validated,
                Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
            };
            let mut context = RunContext::direct(sha256_hex(yaml.as_bytes()));
            context.trainee_label = trainee_label;
            (validated, "yaml", context)
        } else {
            let Some(scenario_id) = request.scenario_id else {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    "session request JSON requires either 'scenario_id' or 'yaml'",
                );
            };
            let pack_id = request
                .pack_id
                .unwrap_or_else(|| state.packs.default_pack_id());
            match state.packs.open_with_metadata(&pack_id, &scenario_id) {
                Ok(opened) => {
                    if opened.approval != "approved" {
                        return error_response(
                            StatusCode::BAD_REQUEST,
                            "scenario is not approved; open it and use Test drive for an unapproved run",
                        );
                    }
                    let context = RunContext {
                        scenario_sha256: opened.scenario_sha256,
                        pack_id: Some(pack_id),
                        pack_version: Some(opened.pack_version),
                        approval: opened.approval,
                        trainee_label,
                    };
                    (opened.validated, "pack", context)
                }
                Err(error) => return error_response(StatusCode::BAD_REQUEST, &error),
            }
        }
    } else {
        let text = match String::from_utf8(body.to_vec()) {
            Ok(text) => text,
            Err(_) => return error_response(StatusCode::BAD_REQUEST, "scenario body is not UTF-8"),
        };
        let validated = match callcraft_core::validate_yaml(&text, false) {
            Ok(validated) => validated,
            Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
        };
        let mut context = RunContext::direct(sha256_hex(text.as_bytes()));
        let header_trainee = headers
            .get("x-callcraft-trainee")
            .and_then(|value| value.to_str().ok());
        context.trainee_label = sanitize_trainee_label(header_trainee);
        (validated, "yaml", context)
    };

    start_session(&state, validated, source, run_context)
}

fn start_session(
    state: &AppState,
    validated: Validated,
    source: &str,
    run_context: RunContext,
) -> Response {
    let scenario = validated.scenario;
    let events = collect_events(&scenario);
    let session = Session::new(&scenario, "api", now_iso());
    let engine = CallerEngine::new(&scenario);
    let session_id = uuid::Uuid::new_v4().to_string();

    {
        let mut sessions = state.sessions.lock().expect("sessions lock");
        prune(&mut sessions);
        sessions.insert(
            session_id.clone(),
            StoredSession {
                scenario: scenario.clone(),
                session,
                engine,
                started: Instant::now(),
                finished: false,
                final_report: None,
                saved: false,
                save_error: None,
                caller_failures: 0,
                caller_disabled: false,
                turn_lock: Arc::new(tokio::sync::Mutex::new(())),
                run_context: run_context.clone(),
            },
        );
    }

    Json(json!({
        "ok": true,
        "session_id": session_id,
        "scenario": summary(&scenario),
        "events": events,
        "warnings": validated.warnings,
        "source": source,
        "pack_id": run_context.pack_id,
        "pack_version": run_context.pack_version,
        "scenario_sha256": run_context.scenario_sha256,
        "approval": run_context.approval,
        "trainee_label": run_context.trainee_label,
    }))
    .into_response()
}

pub(crate) async fn get_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }

    let sessions = state.sessions.lock().expect("sessions lock");
    let Some(stored) = sessions.get(&id) else {
        return error_response(StatusCode::NOT_FOUND, "session not found");
    };

    Json(SessionStateView {
        ok: true,
        scenario: summary(&stored.scenario),
        transcript: stored.session.transcript().cloned().collect(),
        events: stored.session.events().map(str::to_string).collect(),
        finished: stored.finished,
    })
    .into_response()
}

pub(crate) async fn delete_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }

    let mut sessions = state.sessions.lock().expect("sessions lock");
    sessions.remove(&id);
    Json(json!({"ok": true})).into_response()
}

pub(crate) struct TurnOutcome {
    pub(crate) caller: String,
    pub(crate) source: &'static str,
    pub(crate) caller_error: Option<String>,
    pub(crate) transcript: Vec<Utterance>,
    pub(crate) events: Vec<String>,
}

pub(crate) fn record_latency(state: &AppState, id: &str, stage: &str, ms: u64) {
    let mut sessions = state.sessions.lock().expect("sessions lock");
    if let Some(stored) = sessions.get_mut(id) {
        stored.session.add_latency(stage.to_string(), ms);
    }
}

pub(crate) fn record_stt_cost(state: &AppState, id: &str, estimate: cost::CostEstimate) {
    let mut sessions = state.sessions.lock().expect("sessions lock");
    if let Some(stored) = sessions.get_mut(id) {
        if estimate.usd > 0.0 {
            stored.session.cost.add_stt(estimate.usd);
        }
        if estimate.unpriced {
            stored.session.cost.mark_unpriced();
        }
    }
}

pub(crate) fn record_tts_cost(state: &AppState, id: &str, estimate: cost::CostEstimate) {
    let mut sessions = state.sessions.lock().expect("sessions lock");
    if let Some(stored) = sessions.get_mut(id) {
        if estimate.usd > 0.0 {
            stored.session.cost.add_tts(estimate.usd);
        }
        if estimate.unpriced {
            stored.session.cost.mark_unpriced();
        }
    }
}

fn speaker_label(speaker: Speaker) -> &'static str {
    match speaker {
        Speaker::Trainee => "Trainee",
        Speaker::Caller => "Caller",
    }
}

pub(crate) fn session_turn_lock(
    state: &AppState,
    id: &str,
) -> Result<Arc<tokio::sync::Mutex<()>>, Box<Response>> {
    let sessions = state.sessions.lock().expect("sessions lock");
    let Some(stored) = sessions.get(id) else {
        return Err(Box::new(error_response(
            StatusCode::NOT_FOUND,
            "session not found",
        )));
    };
    Ok(stored.turn_lock.clone())
}

/// Resolve one trainee utterance while the caller already holds `turn_lock`.
pub(crate) async fn produce_turn_locked(
    state: &AppState,
    id: &str,
    text: &str,
) -> Result<TurnOutcome, Box<Response>> {
    let (scenario, transcript, events, disclosed, elapsed_s, caller_disabled) = {
        let sessions = state.sessions.lock().expect("sessions lock");
        let Some(stored) = sessions.get(id) else {
            return Err(Box::new(error_response(
                StatusCode::NOT_FOUND,
                "session not found",
            )));
        };
        if stored.finished {
            return Err(Box::new(error_response(
                StatusCode::CONFLICT,
                "session is finished",
            )));
        }
        let transcript = stored
            .session
            .transcript()
            .map(|utterance| {
                (
                    speaker_label(utterance.speaker).to_string(),
                    utterance.text.clone(),
                )
            })
            .collect::<Vec<_>>();
        let events = stored
            .session
            .events()
            .map(str::to_string)
            .collect::<Vec<_>>();
        let disclosed = stored
            .engine
            .disclosed_fact_ids()
            .map(str::to_string)
            .collect::<Vec<_>>();
        (
            stored.scenario.clone(),
            transcript,
            events,
            disclosed,
            stored.started.elapsed().as_secs_f64(),
            stored.caller_disabled,
        )
    };
    let first_caller_turn = transcript
        .iter()
        .all(|(speaker, _)| speaker.as_str() != "Caller");

    let mut llm_reply: Option<(String, Vec<String>)> = None;
    let mut llm_latency_ms: Option<u64> = None;
    let mut llm_cost = cost::CostEstimate {
        usd: 0.0,
        unpriced: false,
    };
    let mut caller_error: Option<String> = None;
    let mut decision_drift = false;
    let mut adapter_failure = false;
    let mut transport_failure = false;

    let caller_config = state.caller.lock().expect("caller lock").clone();
    if caller_config.is_enabled() && !caller_disabled {
        let llm_started = Instant::now();
        // Match caller_llm's actual prompt window (last 8 transcript turns).
        let recent_start = transcript.len().saturating_sub(8);
        let prompt_chars: usize = scenario
            .facts
            .iter()
            .map(|fact| fact.id.len() + fact.value_text().len())
            .sum::<usize>()
            + transcript[recent_start..]
                .iter()
                .map(|(speaker, line)| speaker.len() + line.len())
                .sum::<usize>()
            + text.len()
            + 400;
        match caller_llm::decide(
            &state.http,
            &caller_config,
            &scenario,
            &transcript,
            &events,
            &disclosed,
            elapsed_s,
            text,
        )
        .await
        {
            Ok(decision) => {
                llm_latency_ms = Some(llm_started.elapsed().as_millis() as u64);
                let output_chars = decision.fact_ids.iter().map(String::len).sum::<usize>() + 64;
                llm_cost = cost::estimate_llm_cost_usd(&caller_config, prompt_chars, output_chars);
                match caller_llm::render(
                    &decision,
                    &scenario,
                    &events,
                    text,
                    &disclosed,
                    elapsed_s,
                    first_caller_turn,
                ) {
                    Ok((reply, fact_ids)) => llm_reply = Some((reply, fact_ids)),
                    Err(error) => {
                        decision_drift = error.is_decision();
                        adapter_failure = error.is_adapter();
                        transport_failure = error.is_transport();
                        caller_error = Some(error.message().to_string());
                    }
                }
            }
            Err(error) => {
                llm_latency_ms = Some(llm_started.elapsed().as_millis() as u64);
                if !error.is_transport() {
                    llm_cost = cost::estimate_llm_cost_usd(&caller_config, prompt_chars, 64);
                }
                decision_drift = error.is_decision();
                adapter_failure = error.is_adapter();
                transport_failure = error.is_transport();
                caller_error = Some(error.message().to_string());
            }
        }
    }

    let mut sessions = state.sessions.lock().expect("sessions lock");
    let Some(stored) = sessions.get_mut(id) else {
        return Err(Box::new(error_response(
            StatusCode::NOT_FOUND,
            "session not found",
        )));
    };
    if stored.finished {
        return Err(Box::new(error_response(
            StatusCode::CONFLICT,
            "session is finished",
        )));
    }
    if let Some(ms) = llm_latency_ms {
        stored.session.add_latency("caller_llm".to_string(), ms);
    }
    if llm_cost.usd > 0.0 {
        stored.session.cost.add_llm(llm_cost.usd);
    }
    if llm_cost.unpriced {
        stored.session.cost.mark_unpriced();
    }
    if decision_drift {
        stored.session.drift_rejections += 1;
    }
    if adapter_failure {
        stored.session.adapter_failures += 1;
    }
    if transport_failure {
        stored.caller_failures = stored.caller_failures.saturating_add(1);
        if stored.caller_failures >= 3 {
            stored.caller_disabled = true;
            caller_error =
                Some("caller provider disabled after repeated transport failures".to_string());
        }
    }
    if llm_reply.is_some() {
        stored.caller_failures = 0;
        stored.caller_disabled = false;
    }

    let t_ms = stored.started.elapsed().as_millis() as u64;
    stored
        .session
        .add_utterance(Speaker::Trainee, text.to_string(), t_ms, Vec::new());
    let (caller, source, fact_ids) = match llm_reply {
        Some((reply, fact_ids)) => {
            stored.engine.mark_volunteered();
            for fact_id in &fact_ids {
                stored.engine.mark_disclosed(fact_id);
            }
            (reply, "llm", fact_ids)
        }
        None => {
            let reply = stored.engine.respond(text, t_ms as f64 / 1000.0);
            (reply.text, "deterministic", reply.disclosed)
        }
    };
    stored.session.add_utterance(
        Speaker::Caller,
        caller.clone(),
        t_ms.saturating_add(1),
        fact_ids,
    );

    let transcript = stored.session.transcript().cloned().collect();
    let events = stored.session.events().map(str::to_string).collect();
    Ok(TurnOutcome {
        caller,
        source,
        caller_error,
        transcript,
        events,
    })
}

pub(crate) async fn turn(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    Json(payload): Json<TurnPayload>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    let text = payload.text.trim();
    if text.is_empty() {
        return error_response(StatusCode::BAD_REQUEST, "text is empty");
    }

    let turn_lock = match session_turn_lock(&state, &id) {
        Ok(lock) => lock,
        Err(response) => return *response,
    };
    let _turn_guard = turn_lock.lock().await;

    let started = Instant::now();
    let outcome = match produce_turn_locked(&state, &id, text).await {
        Ok(outcome) => outcome,
        Err(response) => return *response,
    };
    record_latency(&state, &id, "turn", started.elapsed().as_millis() as u64);
    Json(json!({
        "ok": true,
        "caller": outcome.caller,
        "caller_source": outcome.source,
        "caller_error": outcome.caller_error,
        "transcript": outcome.transcript,
        "events": outcome.events,
    }))
    .into_response()
}

pub(crate) async fn event(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    Json(payload): Json<EventPayload>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    let name = payload.name.trim();
    if name.is_empty() {
        return error_response(StatusCode::BAD_REQUEST, "event name is empty");
    }

    let mut sessions = state.sessions.lock().expect("sessions lock");
    let Some(stored) = sessions.get_mut(&id) else {
        return error_response(StatusCode::NOT_FOUND, "session not found");
    };
    if stored.finished {
        return error_response(StatusCode::CONFLICT, "session is finished");
    }

    let t_ms = stored.started.elapsed().as_millis() as u64;
    stored.session.add_event_at(name.to_string(), t_ms);
    stored.engine.note_event(name);
    let events: Vec<&str> = stored.session.events().collect();
    let event_records: Vec<_> = stored.session.recorded_events().collect();
    Json(json!({
        "ok": true,
        "t_ms": t_ms,
        "events": events,
        "event_records": event_records,
    }))
    .into_response()
}

pub(crate) async fn finish(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }

    let turn_lock = match session_turn_lock(&state, &id) {
        Ok(lock) => lock,
        Err(response) => return *response,
    };
    let _turn_guard = turn_lock.lock().await;

    let (report, already_finished, prior_save_error): (Report, bool, Option<String>) = {
        let mut sessions = state.sessions.lock().expect("sessions lock");
        let Some(stored) = sessions.get_mut(&id) else {
            return error_response(StatusCode::NOT_FOUND, "session not found");
        };

        if stored.finished
            && let Some(existing) = stored.final_report.clone()
        {
            (existing, true, stored.save_error.clone())
        } else {
            stored.finished = true;
            let evaluation = callcraft_core::scoring::evaluate(&stored.scenario, &stored.session);
            let log = callcraft_core::to_jsonl(&stored.session, &stored.scenario);
            let built = report::build(
                &stored.scenario,
                &stored.session,
                evaluation,
                &log,
                &stored.run_context,
            );
            stored.final_report = Some(built.clone());
            (built, false, None)
        }
    };

    if already_finished {
        return match state.records.load(&report.session_id) {
            Ok(latest) => Json(json!({
                "ok": true,
                "report": latest,
                "saved": true,
                "save_error": null,
            }))
            .into_response(),
            Err(load_err) => Json(json!({
                "ok": true,
                "report": report,
                "saved": false,
                "save_error": prior_save_error.unwrap_or(load_err),
            }))
            .into_response(),
        };
    }

    let save_error = state.records.save(&report).err();
    {
        let mut sessions = state.sessions.lock().expect("sessions lock");
        if let Some(stored) = sessions.get_mut(&id) {
            stored.saved = save_error.is_none();
            stored.save_error = save_error.clone();
        }
    }

    Json(json!({
        "ok": true,
        "report": report,
        "saved": save_error.is_none(),
        "save_error": save_error,
    }))
    .into_response()
}
