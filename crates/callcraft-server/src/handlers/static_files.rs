use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use serde_json::json;

use crate::AppState;
use crate::auth::{TokenQuery, auth_guard, error_response};

const INDEX_HTML: &str = include_str!("../../../../web/index.html");
const APP_JS: &str = include_str!("../../../../web/app.js");
const LIBRARY_JS: &str = include_str!("../../../../web/library.js");
const LIBRARY_CSS: &str = include_str!("../../../../web/library.css");
const RECORDS_JS: &str = include_str!("../../../../web/records.js");
const AUTHOR_JS: &str = include_str!("../../../../web/author.js");
const SETTINGS_JS: &str = include_str!("../../../../web/settings.js");
const STYLES_CSS: &str = include_str!("../../../../web/styles.css");

pub(crate) async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

pub(crate) async fn app_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        APP_JS,
    )
        .into_response()
}

pub(crate) async fn library_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        LIBRARY_JS,
    )
        .into_response()
}

pub(crate) async fn library_css() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        LIBRARY_CSS,
    )
        .into_response()
}

pub(crate) async fn records_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        RECORDS_JS,
    )
        .into_response()
}

pub(crate) async fn author_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        AUTHOR_JS,
    )
        .into_response()
}

pub(crate) async fn settings_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        SETTINGS_JS,
    )
        .into_response()
}

pub(crate) async fn styles() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        STYLES_CSS,
    )
        .into_response()
}

pub(crate) async fn health(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    Json(json!({"ok": true, "service": "callcraft-server"})).into_response()
}

pub(crate) async fn example(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    Json(json!({"ok": true, "yaml": crate::EXAMPLE_SCENARIO})).into_response()
}

pub(crate) async fn examples_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    let examples: Vec<_> = crate::BUNDLED_EXAMPLES
        .iter()
        .map(|example| {
            json!({
                "id": example.id,
                "title": example.title,
                "incident_type": example.incident_type,
                "difficulty": example.difficulty,
            })
        })
        .collect();
    Json(json!({"ok": true, "examples": examples})).into_response()
}

pub(crate) async fn example_by_id(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<TokenQuery>,
) -> Response {
    if let Some(response) = auth_guard(&state, &headers, &query) {
        return response;
    }
    match crate::BUNDLED_EXAMPLES
        .iter()
        .find(|example| example.id == id)
    {
        Some(example) => Json(json!({
            "ok": true,
            "id": example.id,
            "title": example.title,
            "yaml": example.yaml,
        }))
        .into_response(),
        None => error_response(StatusCode::NOT_FOUND, "example scenario not found"),
    }
}
