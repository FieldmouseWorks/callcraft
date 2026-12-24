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
fn verification_rejects_unconfirmed_statements_and_wrong_numbers() {
    for path in [
        "examples/chest-pain-001.scenario.yaml",
        "examples/structure-fire-001.scenario.yaml",
        "examples/welfare-check-001.scenario.yaml",
    ] {
        let sc = callcraft_core::validate::validate_yaml(&read(path), true)
            .expect(path)
            .scenario;
        let mut session = callcraft_core::session::Session::new(&sc, "test", started_at());
        session.add_utterance(
            callcraft_core::session::Speaker::Trainee,
            "I cannot confirm the address or phone number right now.".to_string(),
            0,
            Vec::new(),
        );
        let eval = scoring::evaluate(&sc, &session);
        for id in ["address_verified", "callback_verified"] {
            let item = eval.items.iter().find(|i| i.id == id).expect(id);
            assert_eq!(
                item.machine_result,
                ItemStatus::Fail,
                "{path} {id} must not pass on a negation statement before disclosure"
            );
        }
    }

    // Wrong street and apartment number must fail verification even when street name matches.
    let welfare = callcraft_core::validate::validate_yaml(
        &read("examples/welfare-check-001.scenario.yaml"),
        true,
    )
    .expect("welfare validates")
    .scenario;
    let mut session = callcraft_core::session::Session::new(&welfare, "test", started_at());
    session.add_utterance(
        callcraft_core::session::Speaker::Caller,
        "309 Birchwood Court, Apartment 4B, Meadowview".to_string(),
        0,
        vec!["address".to_string()],
    );
    session.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "999 Birchwood Court, Apartment 3A?".to_string(),
        1_000,
        Vec::new(),
    );
    let eval = scoring::evaluate(&welfare, &session);
    let addr = eval
        .items
        .iter()
        .find(|item| item.id == "address_verified")
        .expect("address_verified");
    assert_eq!(
        addr.machine_result,
        ItemStatus::Fail,
        "wrong street/apartment number must not pass verification"
    );

    // Empty transcript_regex must never match arbitrary trainee text.
    let mut custom = scenario();
    custom.rubric.items[0].anchors = Some(callcraft_core::scenario::Anchors {
        any_of: vec![callcraft_core::scenario::Anchor {
            transcript_regex: Some(String::new()),
            ..Default::default()
        }],
        ..Default::default()
    });
    let mut hello_session = callcraft_core::session::Session::new(&custom, "test", started_at());
    hello_session.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Hello.".to_string(),
        0,
        Vec::new(),
    );
    let eval = scoring::evaluate(&custom, &hello_session);
    assert_eq!(eval.items[0].machine_result, ItemStatus::Fail);
}

#[test]
fn human_override_requires_observable_evidence_and_preserves_machine_result() {
    let scenario = scenario();
    let bad = run_scripted(&scenario, &script("scripts/bad-call.yaml"), started_at())
        .expect("bad script runs");
    let eval = scoring::evaluate(&scenario, &bad);
    let log = to_jsonl(&bad, &scenario);
    let context = report::RunContext::direct("test-sha");
    let mut built = report::build(&scenario, &bad, eval, &log, &context);
    assert_eq!(built.evaluation.overall, ItemStatus::Fail);

    // Positive override without observable evidence is rejected.
    assert!(
        callcraft_core::apply_override(
            &mut built,
            callcraft_core::HumanOverride {
                item_id: "callback_verified".to_string(),
                result: ItemStatus::Pass,
                by: "Sgt. Rivera".to_string(),
                at: "2026-12-23T20:00:00Z".to_string(),
                evidence: Vec::new(),
                note: Some("Attempt without evidence".to_string()),
            },
        )
        .is_err()
    );

    // Unknown utterance id is rejected.
    assert!(
        callcraft_core::apply_override(
            &mut built,
            callcraft_core::HumanOverride {
                item_id: "callback_verified".to_string(),
                result: ItemStatus::Pass,
                by: "Sgt. Rivera".to_string(),
                at: "2026-12-23T20:00:00Z".to_string(),
                evidence: vec!["u999".to_string()],
                note: Some("Cites nonexistent utterance".to_string()),
            },
        )
        .is_err()
    );

    // Positive override citing a real transcript utterance + observation note succeeds.
    callcraft_core::apply_override(
        &mut built,
        callcraft_core::HumanOverride {
            item_id: "callback_verified".to_string(),
            result: ItemStatus::Pass,
            by: "Sgt. Rivera".to_string(),
            at: "2026-12-23T20:00:00Z".to_string(),
            evidence: vec!["u7".to_string()],
            note: Some("Trainee confirmed callback in u7 after ASR dropped hyphen".to_string()),
        },
    )
    .expect("override applies");

    let item = built
        .evaluation
        .items
        .iter()
        .find(|item| item.id == "callback_verified")
        .expect("callback item");
    assert_eq!(item.result, ItemStatus::Pass);
    assert_eq!(item.machine_result, ItemStatus::Fail);
    assert_eq!(item.overridden_by.as_deref(), Some("Sgt. Rivera"));
    assert!(item.evidence.contains(&"u7".to_string()));
    assert!(
        !built
            .evaluation
            .critical_failures
            .contains(&"callback_verified".to_string())
    );
    assert_eq!(built.evaluation.human_overrides.len(), 1);

    // Invalid override target status is rejected.
    assert!(
        callcraft_core::apply_override(
            &mut built,
            callcraft_core::HumanOverride {
                item_id: "callback_verified".to_string(),
                result: ItemStatus::NeedsHuman,
                by: "Trainer".to_string(),
                at: "2026-12-23T20:00:00Z".to_string(),
                evidence: Vec::new(),
                note: Some("invalid status".to_string()),
            },
        )
        .is_err()
    );
}

#[test]
fn blind_grading_computes_agreement_and_rejects_partial_grades() {
    let scenario = scenario();
    let good = run_scripted(&scenario, &script("scripts/good-call.yaml"), started_at())
        .expect("good script runs");
    let eval = scoring::evaluate(&scenario, &good);

    // Partial blind grade covering only one noncritical item must be rejected.
    let partial = callcraft_core::BlindGrade {
        grader: "Training Officer".to_string(),
        graded_at: "2026-12-23T20:10:00Z".to_string(),
        items: vec![callcraft_core::BlindItemGrade {
            item_id: "stay_on_line".to_string(),
            result: ItemStatus::Pass,
            note: None,
        }],
    };
    assert!(
        callcraft_core::compute_agreement(&eval, &partial).is_err(),
        "partial blind grades must be rejected"
    );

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
fn event_timestamps_cost_and_counters_survive_jsonl_replay() {
    let scenario = scenario();
    let mut session = callcraft_core::session::Session::new(&scenario, "api", started_at());
    session.add_event_at("protocol_card_delivered".to_string(), 42_500);
    session.cost.add_stt(0.012);
    session.cost.add_llm(0.0045);
    session.cost.add_tts(0.008);
    session.cost.mark_unpriced();
    session.drift_rejections = 2;
    session.adapter_failures = 1;
    session.add_latency("stt".to_string(), 600);
    session.add_latency("turn".to_string(), 600);
    session.add_latency("tts".to_string(), 600);
    session.add_latency("voice_roundtrip".to_string(), 1_800);

    let log = to_jsonl(&session, &scenario);
    let context = report::RunContext::direct("test-sha");
    let first = report::to_json(&report::build(
        &scenario,
        &session,
        scoring::evaluate(&scenario, &session),
        &log,
        &context,
    ));

    let replayed = replay(&log).expect("replays");
    let events: Vec<_> = replayed.recorded_events().collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "protocol_card_delivered");
    assert_eq!(events[0].t_ms, 42_500);
    assert_eq!(replayed.drift_rejections, 2);
    assert_eq!(replayed.adapter_failures, 1);
    assert!(replayed.cost.unpriced_usage);

    let built_replay = report::build(
        &scenario,
        &replayed,
        scoring::evaluate(&scenario, &replayed),
        &log,
        &context,
    );
    assert_eq!(built_replay.latency_ms.p50_ms, Some(1_800));
    assert_eq!(first, report::to_json(&built_replay));
}
