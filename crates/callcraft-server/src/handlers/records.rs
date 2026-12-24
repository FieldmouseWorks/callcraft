use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;

use callcraft_core::grading::{
    BlindGrade, BlindItemGrade, HumanOverride, apply_override, compute_agreement,
};
use callcraft_core::scoring::ItemStatus;

use crate::AppState;
use crate::auth::{TokenQuery, auth_guard, error_response};
use crate::records;
use crate::util::now_iso;

#[derive(Debug, Deserialize)]
pub(crate) struct OverridePayload {
    item_id: String,
    result: ItemStatus,
    by: String,
    #[serde(default)]
    evidence: Vec<String>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BlindGradePayload {
    grader: String,
    items: Vec<BlindItemGrade>,
}

fn map_record_error(error: &str) -> StatusCode {
    if error.contains("not found") {
        StatusCode::NOT_FOUND
    } else if error.contains("already has a recorded blind grade") {
        StatusCode::CONFLICT
    } else if error.contains("record write")
        || error.contains("record create")
        || error.contains("record replace")
        || error.contains("sessions directory")
    {
        StatusCode::INTERNAL_SERVER_ERROR
    } else {
        StatusCode::BAD_REQUEST
    }
}

pub(crate) async fn list_records(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    match state.records.list_reports() {
        Ok(reports) => {
            let metrics = records::pilot_metrics(&reports);
            let summaries: Vec<_> = reports.iter().map(records::summarize).collect();
            Json(json!({
                "ok": true,
                "records": summaries,
                "metrics": metrics,
            }))
            .into_response()
        }
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}

pub(crate) async fn get_record(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    match state.records.load(&session_id) {
        Ok(report) => Json(json!({ "ok": true, "report": report })).into_response(),
        Err(error) => error_response(map_record_error(&error), &error),
    }
}

/// Return a strictly blinded view of a saved session for human grading:
/// transcript, recorded events, and rubric item prompts only — no machine
/// results, no evidence highlights, no overall score, and no prior grades.
pub(crate) async fn get_blind_record(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    match state.records.load(&session_id) {
        Ok(report) => {
            let items: Vec<_> = report
                .evaluation
                .items
                .iter()
                .map(|item| {
                    json!({
                        "id": item.id,
                        "description": item.description,
                        "critical": item.critical,
                    })
                })
                .collect();
            Json(json!({
                "ok": true,
                "blind": {
                    "session_id": report.session_id,
                    "scenario_id": report.scenario_id,
                    "scenario_version": report.scenario_version,
                    "approval": report.approval,
                    "trainee_label": report.trainee_label,
                    "mode": report.mode,
                    "started_at": report.started_at,
                    "transcript": report.transcript,
                    "event_records": report.event_records,
                    "items": items,
                }
            }))
            .into_response()
        }
        Err(error) => error_response(map_record_error(&error), &error),
    }
}

pub(crate) async fn override_item(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    Json(payload): Json<OverridePayload>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    let note = payload
        .note
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());
    let entry = HumanOverride {
        item_id: payload.item_id,
        result: payload.result,
        by: payload.by.trim().to_string(),
        at: now_iso(),
        evidence: payload.evidence,
        note,
    };

    match state
        .records
        .update(&session_id, |report| apply_override(report, entry))
    {
        Ok(report) => Json(json!({ "ok": true, "report": report })).into_response(),
        Err(error) => error_response(map_record_error(&error), &error),
    }
}

pub(crate) async fn blind_grade(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
    Json(payload): Json<BlindGradePayload>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    let blind = BlindGrade {
        grader: payload.grader.trim().to_string(),
        graded_at: now_iso(),
        items: payload
            .items
            .into_iter()
            .map(|item| BlindItemGrade {
                item_id: item.item_id,
                result: item.result,
                note: item
                    .note
                    .map(|text| text.trim().to_string())
                    .filter(|text| !text.is_empty()),
            })
            .collect(),
    };

    match state.records.update(&session_id, |report| {
        if report.blind_grade.is_some() {
            return Err(
                "session already has a recorded blind grade; initial pilot measurements are immutable"
                    .to_string(),
            );
        }
        let agreement = compute_agreement(&report.evaluation, &blind)?;
        report.blind_grade = Some(blind);
        report.agreement = Some(agreement);
        Ok(())
    }) {
        Ok(report) => Json(json!({ "ok": true, "report": report })).into_response(),
        Err(error) => error_response(map_record_error(&error), &error),
    }
}

pub(crate) async fn delete_record(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    match state.records.delete(&session_id) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(error) => error_response(map_record_error(&error), &error),
    }
}
