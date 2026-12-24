//! Loopback-only HTTP API and static UI for Callcraft.
//!
//! The Tauri shell starts this server in-process and points its webview at it,
//! so the desktop app and the browser (`callcraft serve`) share one API, one origin
//! model and one test surface.

mod auth;
mod caller_llm;
mod cost;
mod handlers;
pub mod packs;
pub mod providers;
pub mod records;
pub mod speech;
mod util;

pub use providers::CallerConfig;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, patch, post};

use callcraft_core::CallerEngine;
use callcraft_core::scenario::Scenario;
use callcraft_core::session::Session;

pub(crate) struct BundledExample {
    pub id: &'static str,
    pub title: &'static str,
    pub incident_type: &'static str,
    pub difficulty: &'static str,
    pub yaml: &'static str,
}

pub(crate) const BUNDLED_EXAMPLES: &[BundledExample] = &[
    BundledExample {
        id: "chest-pain-001",
        title: "Chest Pain — Adult, Alone at Home",
        incident_type: "medical",
        difficulty: "basic",
        yaml: include_str!("../../../examples/chest-pain-001.scenario.yaml"),
    },
    BundledExample {
        id: "structure-fire-001",
        title: "Structure Fire — Residential Garage",
        incident_type: "fire",
        difficulty: "basic",
        yaml: include_str!("../../../examples/structure-fire-001.scenario.yaml"),
    },
    BundledExample {
        id: "welfare-check-001",
        title: "Welfare Check — Elderly Neighbor (Communication Barrier)",
        incident_type: "police",
        difficulty: "intermediate",
        yaml: include_str!("../../../examples/welfare-check-001.scenario.yaml"),
    },
];

const EXAMPLE_SCENARIO: &str = BUNDLED_EXAMPLES[0].yaml;

#[derive(Clone)]
struct AppState {
    token: Arc<String>,
    sessions: Arc<Mutex<HashMap<String, StoredSession>>>,
    speech: Arc<Mutex<speech::SpeechConfig>>,
    caller: Arc<Mutex<CallerConfig>>,
    settings: providers::SettingsStore,
    packs: packs::PackStore,
    records: records::RecordStore,
    http: reqwest::Client,
}

struct StoredSession {
    scenario: Scenario,
    session: Session,
    engine: CallerEngine,
    started: Instant,
    finished: bool,
    final_report: Option<callcraft_core::report::Report>,
    saved: bool,
    save_error: Option<String>,
    caller_failures: u32,
    caller_disabled: bool,
    turn_lock: Arc<tokio::sync::Mutex<()>>,
    run_context: callcraft_core::report::RunContext,
}

/// Start the loopback server on a background thread.
///
/// Port 0 asks the OS for an ephemeral port. Returns the actual port and a
/// join handle; the caller decides how long to keep it alive.
pub fn start(port: u16, token: String) -> anyhow::Result<(u16, std::thread::JoinHandle<()>)> {
    let settings = providers::SettingsStore::from_env();
    let caller = CallerConfig::load(&settings);
    let speech = speech::SpeechConfig::load(&settings);
    start_with_adapters_and_store(port, token, speech, caller, settings)
}

/// Start with explicit voice adapters and a deterministic caller.
pub fn start_with_config(
    port: u16,
    token: String,
    speech: speech::SpeechConfig,
) -> anyhow::Result<(u16, std::thread::JoinHandle<()>)> {
    start_with_adapters(port, token, speech, CallerConfig::default())
}

/// Start with explicit speech and caller adapter configuration.
pub fn start_with_adapters(
    port: u16,
    token: String,
    speech: speech::SpeechConfig,
    caller: CallerConfig,
) -> anyhow::Result<(u16, std::thread::JoinHandle<()>)> {
    start_with_adapters_and_store(
        port,
        token,
        speech,
        caller,
        providers::SettingsStore::from_env(),
    )
}

/// Start with explicit adapters and settings storage. Tests use this to keep
/// config files out of the real user config directory.
pub fn start_with_adapters_and_store(
    port: u16,
    token: String,
    speech: speech::SpeechConfig,
    caller: CallerConfig,
    settings: providers::SettingsStore,
) -> anyhow::Result<(u16, std::thread::JoinHandle<()>)> {
    start_with_adapters_store_and_packs(
        port,
        token,
        speech,
        caller,
        settings,
        packs::PackStore::from_env(),
    )
}

/// Start with explicit adapters, settings storage, and pack storage. Tests use
/// this to keep agency packs and session records out of the real user data directory.
pub fn start_with_adapters_store_and_packs(
    port: u16,
    token: String,
    speech: speech::SpeechConfig,
    caller: CallerConfig,
    settings: providers::SettingsStore,
    packs: packs::PackStore,
) -> anyhow::Result<(u16, std::thread::JoinHandle<()>)> {
    let records = match std::env::var("CALLCRAFT_SESSIONS_DIR") {
        Ok(dir) => records::RecordStore::with_dir(std::path::PathBuf::from(dir)),
        Err(_) => records::RecordStore::with_dir(
            packs
                .root_dir()
                .parent()
                .unwrap_or_else(|| packs.root_dir())
                .join("sessions"),
        ),
    };
    start_with_stores(port, token, speech, caller, settings, packs, records)
}

/// Start with explicit adapters, settings, packs, and session record storage.
pub fn start_with_stores(
    port: u16,
    token: String,
    speech: speech::SpeechConfig,
    caller: CallerConfig,
    settings: providers::SettingsStore,
    packs: packs::PackStore,
    records: records::RecordStore,
) -> anyhow::Result<(u16, std::thread::JoinHandle<()>)> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", port))?;
    listener.set_nonblocking(true)?;
    let actual_port = listener.local_addr()?.port();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| anyhow::anyhow!("http client: {error}"))?;
    let state = AppState {
        token: Arc::new(token),
        sessions: Arc::new(Mutex::new(HashMap::new())),
        speech: Arc::new(Mutex::new(speech)),
        caller: Arc::new(Mutex::new(caller)),
        settings,
        packs,
        records,
        http,
    };

    let handle = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).expect("listener");
            axum::serve(listener, app(state)).await.expect("server");
        });
    });

    Ok((actual_port, handle))
}

fn app(state: AppState) -> Router {
    Router::new()
        .route("/", get(handlers::static_files::index))
        .route("/app.js", get(handlers::static_files::app_js))
        .route("/library.js", get(handlers::static_files::library_js))
        .route("/library.css", get(handlers::static_files::library_css))
        .route("/records.js", get(handlers::static_files::records_js))
        .route("/author.js", get(handlers::static_files::author_js))
        .route("/settings.js", get(handlers::static_files::settings_js))
        .route("/styles.css", get(handlers::static_files::styles))
        .route("/api/health", get(handlers::static_files::health))
        .route("/api/example", get(handlers::static_files::example))
        .route("/api/examples", get(handlers::static_files::examples_list))
        .route(
            "/api/examples/{id}",
            get(handlers::static_files::example_by_id),
        )
        .route("/api/validate", post(handlers::scenario::validate))
        .route("/api/voice/status", get(handlers::speech::voice_status))
        .route("/api/providers", get(handlers::providers::providers_list))
        .route(
            "/api/providers/test",
            post(handlers::providers::provider_test),
        )
        .route(
            "/api/providers/configure",
            post(handlers::providers::provider_configure),
        )
        .route(
            "/api/providers/reset",
            post(handlers::providers::provider_reset),
        )
        .route(
            "/api/speech/providers",
            get(handlers::speech::speech_providers),
        )
        .route("/api/speech/test", post(handlers::speech::speech_test))
        .route(
            "/api/speech/configure",
            post(handlers::speech::speech_configure),
        )
        .route("/api/speech/reset", post(handlers::speech::speech_reset))
        .route(
            "/api/scenario/parse",
            post(handlers::scenario::parse_scenario),
        )
        .route(
            "/api/scenario/validate",
            post(handlers::scenario::validate_scenario_json),
        )
        .route(
            "/api/scenario/render",
            post(handlers::scenario::render_scenario),
        )
        .route(
            "/api/packs",
            get(handlers::packs::list_packs).post(handlers::packs::create_pack),
        )
        .route("/api/packs/{pack_id}", patch(handlers::packs::update_pack))
        .route(
            "/api/packs/scenarios",
            post(handlers::packs::save_default_scenario),
        )
        .route(
            "/api/packs/{pack_id}/scenarios",
            post(handlers::packs::save_scenario),
        )
        .route(
            "/api/packs/{pack_id}/scenarios/{scenario_id}",
            get(handlers::packs::open_scenario),
        )
        .route(
            "/api/packs/{pack_id}/scenarios/{scenario_id}/approve",
            post(handlers::packs::approve_scenario),
        )
        .route(
            "/api/packs/{pack_id}/scenarios/{scenario_id}/retire",
            post(handlers::packs::retire_scenario),
        )
        .route(
            "/api/packs/{pack_id}/export",
            post(handlers::packs::export_pack),
        )
        .route(
            "/api/packs/import/inspect",
            post(handlers::packs::inspect_import),
        )
        .route("/api/packs/import", post(handlers::packs::import_pack))
        .route(
            "/api/packs/{pack_id}/rollback",
            post(handlers::packs::rollback_pack),
        )
        .route("/api/sessions", post(handlers::sessions::create_session))
        .route(
            "/api/sessions/{id}",
            get(handlers::sessions::get_session).delete(handlers::sessions::delete_session),
        )
        .route("/api/sessions/{id}/turns", post(handlers::sessions::turn))
        .route("/api/sessions/{id}/events", post(handlers::sessions::event))
        .route(
            "/api/sessions/{id}/finish",
            post(handlers::sessions::finish),
        )
        .route(
            "/api/sessions/{id}/voice-turn",
            post(handlers::speech::voice_turn),
        )
        .route("/api/records", get(handlers::records::list_records))
        .route(
            "/api/records/{session_id}",
            get(handlers::records::get_record).delete(handlers::records::delete_record),
        )
        .route(
            "/api/records/{session_id}/blind",
            get(handlers::records::get_blind_record),
        )
        .route(
            "/api/records/{session_id}/override",
            post(handlers::records::override_item),
        )
        .route(
            "/api/records/{session_id}/blind-grade",
            post(handlers::records::blind_grade),
        )
        .layer(DefaultBodyLimit::max(16 * 1024 * 1024))
        .with_state(state)
}
