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
    note: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BlindGradePayload {
    grader: String,
    items: Vec<BlindItemGrade>,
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
        Err(error) => {
            let status = if error.contains("not found") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            error_response(status, &error)
        }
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
    let mut report = match state.records.load(&session_id) {
        Ok(report) => report,
        Err(error) => {
            let status = if error.contains("not found") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            return error_response(status, &error);
        }
    };

    let note = payload
        .note
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());
    let entry = HumanOverride {
        item_id: payload.item_id,
        result: payload.result,
        by: payload.by.trim().to_string(),
        at: now_iso(),
        note,
    };

    if let Err(error) = apply_override(&mut report.evaluation, entry) {
        return error_response(StatusCode::BAD_REQUEST, &error);
    }

    if let Err(error) = state.records.save(&report) {
        return error_response(StatusCode::INTERNAL_SERVER_ERROR, &error);
    }

    Json(json!({ "ok": true, "report": report })).into_response()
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
    let mut report = match state.records.load(&session_id) {
        Ok(report) => report,
        Err(error) => {
            let status = if error.contains("not found") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            return error_response(status, &error);
        }
    };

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

    let agreement = match compute_agreement(&report.evaluation, &blind) {
        Ok(agreement) => agreement,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error),
    };

    report.blind_grade = Some(blind);
    report.agreement = Some(agreement);

    if let Err(error) = state.records.save(&report) {
        return error_response(StatusCode::INTERNAL_SERVER_ERROR, &error);
    }

    Json(json!({ "ok": true, "report": report })).into_response()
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
        Err(error) => {
            let status = if error.contains("not found") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            error_response(status, &error)
        }
    }
}
