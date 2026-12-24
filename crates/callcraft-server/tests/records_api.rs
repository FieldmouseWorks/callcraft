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

    // Records endpoint requires per-launch token.
    let unauth = client
        .get(format!("{base}/api/records"))
        .send()
        .expect("unauth records");
    assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

    // Run a bad call with a trainee pseudonym and an observer event.
    let scenario = read("examples/chest-pain-001.scenario.yaml");
    let script = parse_script(&read("scripts/bad-call.yaml")).expect("script parses");

    let created: Value = client
        .post(format!("{base}/api/sessions"))
        .header("X-Callcraft-Token", token)
        .header("X-Callcraft-Trainee", "Trainee Alpha")
        .body(scenario)
        .send()
        .expect("create session")
        .json()
        .expect("create JSON");
    assert_eq!(created["trainee_label"], "Trainee Alpha");
    let live_id = created["session_id"].as_str().expect("live id");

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
    assert_eq!(finished["report"]["trainee_label"], "Trainee Alpha");
    assert_eq!(
        finished["report"]["event_records"]
            .as_array()
            .expect("event_records")
            .len(),
        1
    );

    // Listing shows the saved record.
    let listing: Value = client
        .get(format!("{base}/api/records"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("list records")
        .json()
        .expect("list JSON");
    assert_eq!(listing["records"].as_array().expect("records").len(), 1);
    assert_eq!(listing["records"][0]["trainee_label"], "Trainee Alpha");

    // Apply a human override and verify it persists.
    let overridden: Value = client
        .post(format!("{base}/api/records/{record_id}/override"))
        .header("X-Callcraft-Token", token)
        .json(&json!({
            "item_id": "callback_verified",
            "result": "pass",
            "by": "Sgt. Lin",
            "note": "Confirmed on radio"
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

    // Submit blind human grades matching machine_result on every item.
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

    // Reload record and check aggregate pilot metrics.
    let fetched: Value = client
        .get(format!("{base}/api/records/{record_id}"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("get record")
        .json()
        .expect("get JSON");
    assert_eq!(fetched["report"]["blind_grade"]["grader"], "Capt. Okafor");

    let metrics_listing: Value = client
        .get(format!("{base}/api/records"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("metrics list")
        .json()
        .expect("metrics JSON");
    assert_eq!(
        metrics_listing["metrics"]["blind_graded_sessions"],
        json!(1)
    );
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

    let after = client
        .get(format!("{base}/api/records/{record_id}"))
        .header("X-Callcraft-Token", token)
        .send()
        .expect("after delete");
    assert_eq!(after.status(), reqwest::StatusCode::NOT_FOUND);
}
