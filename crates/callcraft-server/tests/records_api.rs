use std::path::PathBuf;

use callcraft_core::session::parse_script;
use callcraft_server::packs::PackStore;
use callcraft_server::providers::SettingsStore;
use callcraft_server::records::RecordStore;
use callcraft_server::speech::SpeechConfig;
use callcraft_server::{CallerConfig, start_with_stores};
use serde_json::{Value, json};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn read(relative: &str) -> String {
    std::fs::read_to_string(root().join(relative)).expect("fixture read")
}

#[test]
fn finished_sessions_persist_and_support_overrides_and_blind_grading() {
    let dir = tempfile::tempdir().expect("tempdir");
    let token = "test-token";
    let (port, _handle) = start_with_stores(
        0,
        token.to_string(),
        SpeechConfig::default(),
        CallerConfig::default(),
        SettingsStore::with_path(dir.path().join("adapters.json"), false),
        PackStore::with_root(dir.path().join("packs")),
        RecordStore::with_dir(dir.path().join("sessions")),
    )
    .expect("server starts");

    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::blocking::Client::new();

    // Records and health endpoints require per-launch token.
    assert_eq!(
        client
            .get(format!("{base}/api/records"))
            .send()
            .expect("unauth records")
            .status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(format!("{base}/api/health"))
            .send()
            .expect("unauth health")
            .status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(format!("{base}/api/health"))
            .header("X-Callcraft-Token", token)
            .send()
            .expect("auth health")
            .status(),
        reqwest::StatusCode::OK
    );

    // Run a bad call with a UTF-8 non-Latin trainee pseudonym and an observer event.
    let scenario = read("examples/chest-pain-001.scenario.yaml");
    let script = parse_script(&read("scripts/bad-call.yaml")).expect("script parses");

    let created: Value = client
        .post(format!("{base}/api/sessions"))
        .header("X-Callcraft-Token", token)
        .json(&json!({
            "yaml": scenario,
            "trainee_label": "Trainee 花子"
        }))
        .send()
        .expect("create session")
        .json()
        .expect("create JSON");
    assert_eq!(created["trainee_label"], "Trainee 花子");
    let live_id = created["session_id"].as_str().expect("live id").to_string();

    for turn in script.turns {
        if let Some(text) = turn.text {
            client
                .post(format!("{base}/api/sessions/{live_id}/turns"))
                .header("X-Callcraft-Token", token)
                .json(&json!({"text": text}))
                .send()
                .expect("turn");
        }
    }

    // Add a spoken-word callback readback (u9) that numeric matching misses,
    // giving genuine observable evidence for the human override test below.
    client
        .post(format!("{base}/api/sessions/{live_id}/turns"))
        .header("X-Callcraft-Token", token)
        .json(&json!({"text": "Got it, five five five zero one four two, right?"}))
        .send()
        .expect("spoken callback turn");

    let ev_res: Value = client
        .post(format!("{base}/api/sessions/{live_id}/events"))
        .header("X-Callcraft-Token", token)
        .json(&json!({"name": "priority_marked"}))
        .send()
        .expect("event")
        .json()
        .expect("event JSON");
    assert!(ev_res["t_ms"].as_u64().is_some());

    let finished: Value = client
        .post(format!("{base}/api/sessions/{live_id}/finish"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("finish")
        .json()
        .expect("finish JSON");
    assert_eq!(finished["saved"], json!(true));
    let record_id = finished["report"]["session_id"]
        .as_str()
        .expect("record id")
        .to_string();
    assert_eq!(finished["report"]["trainee_label"], "Trainee 花子");
    assert_eq!(
        finished["report"]["event_records"]
            .as_array()
            .expect("event_records")
            .len(),
        1
    );

    // Listing hides overall score until blind-graded.
    let listing: Value = client
        .get(format!("{base}/api/records"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("list records")
        .json()
        .expect("list JSON");
    assert_eq!(listing["records"].as_array().expect("records").len(), 1);
    assert_eq!(listing["records"][0]["trainee_label"], "Trainee 花子");
    assert!(listing["records"][0]["overall"].is_null());

    // Blind endpoint omits machine results, evidence, and overall score.
    let blind_view: Value = client
        .get(format!("{base}/api/records/{record_id}/blind"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("blind view")
        .json()
        .expect("blind JSON");
    assert!(blind_view["blind"]["evaluation"].is_null());
    let blind_items_meta = blind_view["blind"]["items"]
        .as_array()
        .expect("blind items");
    assert!(!blind_items_meta.is_empty());
    assert!(blind_items_meta[0].get("result").is_none());
    assert!(blind_items_meta[0].get("machine_result").is_none());
    assert!(blind_items_meta[0].get("evidence").is_none());

    // Positive override without observable evidence is rejected.
    let bad_override = client
        .post(format!("{base}/api/records/{record_id}/override"))
        .header("X-Callcraft-Token", token)
        .json(&json!({
            "item_id": "callback_verified",
            "result": "pass",
            "by": "Sgt. Lin",
            "note": "No evidence cited"
        }))
        .send()
        .expect("bad override");
    assert_eq!(bad_override.status(), reqwest::StatusCode::BAD_REQUEST);

    // Positive override citing valid transcript evidence (u9 spoken callback) succeeds.
    let overridden: Value = client
        .post(format!("{base}/api/records/{record_id}/override"))
        .header("X-Callcraft-Token", token)
        .json(&json!({
            "item_id": "callback_verified",
            "result": "pass",
            "by": "Sgt. Lin",
            "evidence": ["u9"],
            "note": "Trainee confirmed 555-0142 in spoken words in u9"
        }))
        .send()
        .expect("override")
        .json()
        .expect("override JSON");
    assert_eq!(overridden["ok"], json!(true));
    assert_eq!(
        overridden["report"]["evaluation"]["human_overrides"]
            .as_array()
            .expect("overrides")
            .len(),
        1
    );

    // Partial blind grade is rejected.
    let partial_blind = client
        .post(format!("{base}/api/records/{record_id}/blind-grade"))
        .header("X-Callcraft-Token", token)
        .json(&json!({
            "grader": "Capt. Okafor",
            "items": [{"item_id": "stay_on_line", "result": "fail"}],
        }))
        .send()
        .expect("partial blind");
    assert_eq!(partial_blind.status(), reqwest::StatusCode::BAD_REQUEST);

    // Complete blind grade matching machine_result on every item succeeds.
    let blind_items: Vec<Value> = overridden["report"]["evaluation"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            json!({
                "item_id": item["id"],
                "result": item["machine_result"],
            })
        })
        .collect();
    let graded: Value = client
        .post(format!("{base}/api/records/{record_id}/blind-grade"))
        .header("X-Callcraft-Token", token)
        .json(&json!({
            "grader": "Capt. Okafor",
            "items": blind_items,
        }))
        .send()
        .expect("blind grade")
        .json()
        .expect("blind grade JSON");
    assert_eq!(graded["ok"], json!(true));
    assert_eq!(graded["report"]["agreement"]["agreement_rate"], json!(1.0));
    assert_eq!(
        graded["report"]["agreement"]["critical_all_agree"],
        json!(true)
    );

    // Re-submitting blind grade after reveal is rejected (409 Conflict).
    let regrade = client
        .post(format!("{base}/api/records/{record_id}/blind-grade"))
        .header("X-Callcraft-Token", token)
        .json(&json!({
            "grader": "Capt. Okafor",
            "items": blind_items,
        }))
        .send()
        .expect("regrade attempt");
    assert_eq!(regrade.status(), reqwest::StatusCode::CONFLICT);

    // Repeated finish on the live session id must be idempotent and preserve overrides & blind grade.
    let repeated_finish: Value = client
        .post(format!("{base}/api/sessions/{live_id}/finish"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("repeat finish")
        .json()
        .expect("repeat finish JSON");
    assert_eq!(repeated_finish["saved"], json!(true));
    assert_eq!(
        repeated_finish["report"]["evaluation"]["human_overrides"]
            .as_array()
            .expect("preserved overrides")
            .len(),
        1
    );
    assert_eq!(
        repeated_finish["report"]["blind_grade"]["grader"],
        "Capt. Okafor"
    );

    // Listing now reveals overall score and separate voice/text latency metrics.
    let metrics_listing: Value = client
        .get(format!("{base}/api/records"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("metrics list")
        .json()
        .expect("metrics JSON");
    assert!(metrics_listing["records"][0]["overall"].is_string());
    assert_eq!(
        metrics_listing["metrics"]["blind_graded_sessions"],
        json!(1)
    );
    assert_eq!(metrics_listing["metrics"]["voice_sessions"], json!(0));
    assert_eq!(metrics_listing["metrics"]["text_sessions"], json!(1));
    assert!(metrics_listing["metrics"]["voice_p50_latency_ms"].is_null());
    assert!(metrics_listing["metrics"]["text_p50_latency_ms"].is_u64());
    assert_eq!(
        metrics_listing["metrics"]["overall_agreement_rate"],
        json!(1.0)
    );
    assert_eq!(
        metrics_listing["metrics"]["critical_all_agree"],
        json!(true)
    );

    // Path traversal id is rejected; valid delete removes the record.
    let bad_id = client
        .get(format!("{base}/api/records/..%2Fsecret"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("bad id");
    assert_eq!(bad_id.status(), reqwest::StatusCode::BAD_REQUEST);

    let deleted = client
        .delete(format!("{base}/api/records/{record_id}"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("delete record");
    assert!(deleted.status().is_success());

    // After deletion, repeating finish must report saved: false instead of falsely claiming saved.
    let after_delete_finish: Value = client
        .post(format!("{base}/api/sessions/{live_id}/finish"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("repeat finish after delete")
        .json()
        .expect("repeat finish after delete JSON");
    assert_eq!(after_delete_finish["saved"], json!(false));

    let after = client
        .get(format!("{base}/api/records/{record_id}"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("after delete");
    assert_eq!(after.status(), reqwest::StatusCode::NOT_FOUND);
}
