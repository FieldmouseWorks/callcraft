use std::path::PathBuf;

use callcraft_core::report;
use callcraft_core::scoring::{self, ItemStatus};
use callcraft_core::session::{Script, parse_script, run_scripted};
use callcraft_core::{CallerEngine, Scenario, replay, to_jsonl};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn read(relative: &str) -> String {
    std::fs::read_to_string(root().join(relative)).expect("fixture read")
}

fn scenario() -> Scenario {
    callcraft_core::validate::validate_yaml(&read("examples/chest-pain-001.scenario.yaml"), false)
        .expect("example validates")
        .scenario
}

fn script(relative: &str) -> Script {
    parse_script(&read(relative)).expect("script parses")
}

fn started_at() -> String {
    "2026-11-15T00:00:00Z".to_string()
}

#[test]
fn caller_discloses_asked_fact_only() {
    let scenario = scenario();
    let mut engine = CallerEngine::new(&scenario);

    let address = engine.respond("Where are you located?", 0.0);
    assert_eq!(address.text, "1234 Firwood Lane, Cedar Hollow");
    assert_eq!(address.disclosed, vec!["address".to_string()]);

    let mut engine = CallerEngine::new(&scenario);
    let callback = engine.respond("What's the best number to reach you?", 0.0);
    assert_eq!(callback.text, "555-0142");
    assert!(!callback.text.contains("Firwood"));
}

#[test]
fn good_call_passes_and_bad_call_fails() {
    let scenario = scenario();

    let good = run_scripted(&scenario, &script("scripts/good-call.yaml"), started_at())
        .expect("good script runs");
    let good_eval = scoring::evaluate(&scenario, &good);
    assert_eq!(good_eval.overall, ItemStatus::Pass);
    assert!(good_eval.critical_failures.is_empty());

    let bad = run_scripted(&scenario, &script("scripts/bad-call.yaml"), started_at())
        .expect("bad script runs");
    let bad_eval = scoring::evaluate(&scenario, &bad);
    assert_eq!(bad_eval.overall, ItemStatus::Fail);
    assert!(
        bad_eval
            .critical_failures
            .contains(&"callback_verified".to_string()),
        "callback_verified should be a critical failure, got {:?}",
        bad_eval.critical_failures
    );
}

#[test]
fn starter_fire_and_police_scenarios_score_good_and_bad_calls() {
    for (scenario_path, good_path, bad_path, expected_failure) in [
        (
            "examples/structure-fire-001.scenario.yaml",
            "scripts/fire-good-call.yaml",
            "scripts/fire-bad-call.yaml",
            "occupants_accounted",
        ),
        (
            "examples/welfare-check-001.scenario.yaml",
            "scripts/welfare-good-call.yaml",
            "scripts/welfare-bad-call.yaml",
            "safety_weapons_checked",
        ),
    ] {
        let scenario = callcraft_core::validate::validate_yaml(&read(scenario_path), true)
            .expect(scenario_path)
            .scenario;

        let good = run_scripted(&scenario, &script(good_path), started_at()).expect(good_path);
        let good_eval = scoring::evaluate(&scenario, &good);
        assert_eq!(
            good_eval.overall,
            ItemStatus::Pass,
            "{scenario_path} good call failed: {:?}",
            good_eval.critical_failures
        );
        assert!(good_eval.critical_failures.is_empty());

        let bad = run_scripted(&scenario, &script(bad_path), started_at()).expect(bad_path);
        let bad_eval = scoring::evaluate(&scenario, &bad);
        assert_eq!(bad_eval.overall, ItemStatus::Fail);
        assert!(
            bad_eval
                .critical_failures
                .contains(&expected_failure.to_string()),
            "{scenario_path} bad call missing {expected_failure}, got {:?}",
            bad_eval.critical_failures
        );
    }
}

#[test]
fn replay_produces_byte_identical_report() {
    let scenario = scenario();
    let session = run_scripted(&scenario, &script("scripts/good-call.yaml"), started_at())
        .expect("script runs");
    let log = to_jsonl(&session, &scenario);

    let first_eval = scoring::evaluate(&scenario, &session);
    let context = report::RunContext::direct("test-scenario-sha");
    let first_report = report::build(&scenario, &session, first_eval, &log, &context);
    let first_json = report::to_json(&first_report);

    let replayed = replay(&log).expect("log replays");
    let second_eval = scoring::evaluate(&scenario, &replayed);
    let second_report = report::build(&scenario, &replayed, second_eval, &log, &context);
    let second_json = report::to_json(&second_report);

    assert_eq!(first_json, second_json);
}

#[test]
fn utterance_pair_enforces_second_element_in_scoring() {
    let mut scenario = scenario();
    let mut session = callcraft_core::session::Session::new(&scenario, "test", started_at());
    session.add_utterance(
        callcraft_core::session::Speaker::Caller,
        "1234 Firwood Lane, Cedar Hollow".to_string(),
        0,
        vec!["address".to_string()],
    );
    session.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Copy, 1234 Firwood Lane, Cedar Hollow.".to_string(),
        1_000,
        Vec::new(),
    );

    // Replace address_verified with only an utterance_pair whose second element is invalid.
    let address_item = scenario
        .rubric
        .items
        .iter_mut()
        .find(|item| item.id == "address_verified")
        .expect("address_verified item");
    address_item.anchors = Some(callcraft_core::scenario::Anchors {
        any_of: vec![callcraft_core::scenario::Anchor {
            utterance_pair: Some(vec!["caller_address".to_string(), "anything".to_string()]),
            ..Default::default()
        }],
        ..Default::default()
    });

    let eval = scoring::evaluate(&scenario, &session);
    let result = eval
        .items
        .iter()
        .find(|item| item.id == "address_verified")
        .expect("result");
    assert_eq!(
        result.machine_result,
        ItemStatus::Fail,
        "invalid second element must not pass utterance_pair scoring"
    );

    // With a second element pointing at callback instead of address, repeating only address fails.
    let address_item = scenario
        .rubric
        .items
        .iter_mut()
        .find(|item| item.id == "address_verified")
        .expect("address_verified item");
    address_item.anchors = Some(callcraft_core::scenario::Anchors {
        any_of: vec![callcraft_core::scenario::Anchor {
            utterance_pair: Some(vec![
                "caller_address".to_string(),
                "trainee_callback_repeat".to_string(),
            ]),
            ..Default::default()
        }],
        ..Default::default()
    });
    let eval = scoring::evaluate(&scenario, &session);
    let result = eval
        .items
        .iter()
        .find(|item| item.id == "address_verified")
        .expect("result");
    assert_eq!(result.machine_result, ItemStatus::Fail);

    // Repeating the matching address with trainee_address_repeat passes.
    let address_item = scenario
        .rubric
        .items
        .iter_mut()
        .find(|item| item.id == "address_verified")
        .expect("address_verified item");
    address_item.anchors = Some(callcraft_core::scenario::Anchors {
        any_of: vec![callcraft_core::scenario::Anchor {
            utterance_pair: Some(vec![
                "caller_address".to_string(),
                "trainee_address_repeat".to_string(),
            ]),
            ..Default::default()
        }],
        ..Default::default()
    });
    let eval = scoring::evaluate(&scenario, &session);
    let result = eval
        .items
        .iter()
        .find(|item| item.id == "address_verified")
        .expect("result");
    assert_eq!(result.machine_result, ItemStatus::Pass);
}

#[test]
fn human_override_updates_result_without_polluting_machine_result() {
    let scenario = scenario();
    let bad = run_scripted(&scenario, &script("scripts/bad-call.yaml"), started_at())
        .expect("bad script runs");
    let mut eval = scoring::evaluate(&scenario, &bad);
    assert_eq!(eval.overall, ItemStatus::Fail);

    // Override a failing critical item to Pass; machine_result must remain Fail.
    callcraft_core::apply_override(
        &mut eval,
        callcraft_core::HumanOverride {
            item_id: "callback_verified".to_string(),
            result: ItemStatus::Pass,
            by: "Sgt. Rivera".to_string(),
            at: "2026-12-23T20:00:00Z".to_string(),
            note: Some("Verified verbally on side channel".to_string()),
        },
    )
    .expect("override applies");

    let item = eval
        .items
        .iter()
        .find(|item| item.id == "callback_verified")
        .expect("callback item");
    assert_eq!(item.result, ItemStatus::Pass);
    assert_eq!(item.machine_result, ItemStatus::Fail);
    assert_eq!(item.overridden_by.as_deref(), Some("Sgt. Rivera"));
    assert!(
        !eval
            .critical_failures
            .contains(&"callback_verified".to_string())
    );
    assert_eq!(eval.human_overrides.len(), 1);

    // Invalid override inputs are rejected.
    assert!(
        callcraft_core::apply_override(
            &mut eval,
            callcraft_core::HumanOverride {
                item_id: "callback_verified".to_string(),
                result: ItemStatus::NeedsHuman,
                by: "Trainer".to_string(),
                at: "2026-12-23T20:00:00Z".to_string(),
                note: None,
            },
        )
        .is_err()
    );
}

#[test]
fn blind_grading_computes_agreement_and_critical_parity() {
    let scenario = scenario();
    let good = run_scripted(&scenario, &script("scripts/good-call.yaml"), started_at())
        .expect("good script runs");
    let eval = scoring::evaluate(&scenario, &good);

    // Agree on every item.
    let all_agree = callcraft_core::BlindGrade {
        grader: "Training Officer".to_string(),
        graded_at: "2026-12-23T20:10:00Z".to_string(),
        items: eval
            .items
            .iter()
            .map(|item| callcraft_core::BlindItemGrade {
                item_id: item.id.clone(),
                result: item.machine_result,
                note: None,
            })
            .collect(),
    };
    let summary = callcraft_core::compute_agreement(&eval, &all_agree).expect("agreement computes");
    assert_eq!(summary.comparable_items, eval.items.len());
    assert_eq!(summary.agreed_items, eval.items.len());
    assert_eq!(summary.agreement_rate, 1.0);
    assert!(summary.critical_all_agree);
    assert!(summary.disagreements.is_empty());

    // Disagree on one critical item.
    let mut one_disagree = all_agree;
    one_disagree.items[0].result = ItemStatus::Fail;
    let summary =
        callcraft_core::compute_agreement(&eval, &one_disagree).expect("disagreement computes");
    assert!(!summary.critical_all_agree);
    assert_eq!(summary.disagreements.len(), 1);
    assert!(summary.agreement_rate < 1.0);
}

#[test]
fn event_timestamps_survive_jsonl_replay() {
    let scenario = scenario();
    let mut session = callcraft_core::session::Session::new(&scenario, "api", started_at());
    session.add_event_at("protocol_card_delivered".to_string(), 42_500);
    let log = to_jsonl(&session, &scenario);
    let replayed = replay(&log).expect("replays");
    let events: Vec<_> = replayed.recorded_events().collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "protocol_card_delivered");
    assert_eq!(events[0].t_ms, 42_500);
}
