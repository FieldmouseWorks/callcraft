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

    // Wrong street name (Maple Lane instead of Firwood Lane) and extra phone digit must fail.
    let chest = scenario();
    let mut wrong_street = callcraft_core::session::Session::new(&chest, "test", started_at());
    wrong_street.add_utterance(
        callcraft_core::session::Speaker::Caller,
        "1234 Firwood Lane, Cedar Hollow".to_string(),
        0,
        vec!["address".to_string()],
    );
    wrong_street.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Confirming 1234 Maple Lane, Cedar Hollow.".to_string(),
        1_000,
        Vec::new(),
    );
    wrong_street.add_utterance(
        callcraft_core::session::Speaker::Caller,
        "555-0142".to_string(),
        2_000,
        vec!["callback".to_string()],
    );
    wrong_street.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Confirming 555-01429.".to_string(),
        3_000,
        Vec::new(),
    );
    let eval = scoring::evaluate(&chest, &wrong_street);
    assert_eq!(
        eval.items
            .iter()
            .find(|i| i.id == "address_verified")
            .expect("address_verified")
            .machine_result,
        ItemStatus::Fail,
        "wrong street name must fail verification"
    );
    assert_eq!(
        eval.items
            .iter()
            .find(|i| i.id == "callback_verified")
            .expect("callback_verified")
            .machine_result,
        ItemStatus::Fail,
        "extra phone digit must fail verification"
    );

    // Single-digit house number mismatch must fail verification.
    let mut single_digit = chest.clone();
    single_digit
        .facts
        .iter_mut()
        .find(|f| f.id == "address")
        .expect("address fact")
        .value = callcraft_core::scenario::FactValue::Text("7 Oak Street".to_string());
    let mut sd_session = callcraft_core::session::Session::new(&single_digit, "test", started_at());
    sd_session.add_utterance(
        callcraft_core::session::Speaker::Caller,
        "7 Oak Street".to_string(),
        0,
        vec!["address".to_string()],
    );
    sd_session.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Got it, 9 Oak Street.".to_string(),
        1_000,
        Vec::new(),
    );
    let eval = scoring::evaluate(&single_digit, &sd_session);
    assert_eq!(
        eval.items
            .iter()
            .find(|i| i.id == "address_verified")
            .expect("address_verified")
            .machine_result,
        ItemStatus::Fail,
        "wrong single-digit house number must fail verification"
    );

    // Unordered landmark/wrong-street ("742 Maple Road, Pinebrook, near Alder Ridge") must fail.
    let fire = callcraft_core::validate::validate_yaml(
        &read("examples/structure-fire-001.scenario.yaml"),
        true,
    )
    .expect("fire validates")
    .scenario;
    let mut fire_reordered = callcraft_core::session::Session::new(&fire, "test", started_at());
    fire_reordered.add_utterance(
        callcraft_core::session::Speaker::Caller,
        "742 Alder Ridge Road, Pinebrook".to_string(),
        0,
        vec!["address".to_string()],
    );
    fire_reordered.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Confirming 742 Maple Road, Pinebrook, near Alder Ridge.".to_string(),
        1_000,
        Vec::new(),
    );
    let eval = scoring::evaluate(&fire, &fire_reordered);
    assert_eq!(
        eval.items
            .iter()
            .find(|i| i.id == "address_verified")
            .expect("address_verified")
            .machine_result,
        ItemStatus::Fail,
        "reordered street/landmark tokens must not pass verification"
    );

    // Address with ZIP code (7+ total digits) must still verify as an address, not a phone number.
    let mut zip_scenario = chest.clone();
    zip_scenario
        .facts
        .iter_mut()
        .find(|f| f.id == "address")
        .expect("address fact")
        .value = callcraft_core::scenario::FactValue::Text(
        "1234 N Firwood Lane, Cedar Hollow 90210".to_string(),
    );
    let mut zip_good = callcraft_core::session::Session::new(&zip_scenario, "test", started_at());
    zip_good.add_utterance(
        callcraft_core::session::Speaker::Caller,
        "1234 N Firwood Lane, Cedar Hollow 90210".to_string(),
        0,
        vec!["address".to_string()],
    );
    zip_good.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Confirming 1234 N Firwood Lane, Cedar Hollow 90210.".to_string(),
        1_000,
        Vec::new(),
    );
    let eval = scoring::evaluate(&zip_scenario, &zip_good);
    assert_eq!(
        eval.items
            .iter()
            .find(|i| i.id == "address_verified")
            .expect("address_verified")
            .machine_result,
        ItemStatus::Pass,
        "exact address with ZIP code and single-letter direction must pass"
    );

    let mut zip_bad_dir =
        callcraft_core::session::Session::new(&zip_scenario, "test", started_at());
    zip_bad_dir.add_utterance(
        callcraft_core::session::Speaker::Caller,
        "1234 N Firwood Lane, Cedar Hollow 90210".to_string(),
        0,
        vec!["address".to_string()],
    );
    zip_bad_dir.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Confirming 1234 S Firwood Lane, Cedar Hollow 90210.".to_string(),
        1_000,
        Vec::new(),
    );
    let eval = scoring::evaluate(&zip_scenario, &zip_bad_dir);
    assert_eq!(
        eval.items
            .iter()
            .find(|i| i.id == "address_verified")
            .expect("address_verified")
            .machine_result,
        ItemStatus::Fail,
        "wrong single-letter direction (S vs N) must fail verification"
    );

    // Unicode street names and "Ste" as a street name (not a unit label) must be verified accurately.
    let mut unicode_sc = chest.clone();
    unicode_sc
        .facts
        .iter_mut()
        .find(|f| f.id == "address")
        .expect("address fact")
        .value = callcraft_core::scenario::FactValue::Text("1234 北路".to_string());
    let mut unicode_bad = callcraft_core::session::Session::new(&unicode_sc, "test", started_at());
    unicode_bad.add_utterance(
        callcraft_core::session::Speaker::Caller,
        "1234 北路".to_string(),
        0,
        vec!["address".to_string()],
    );
    unicode_bad.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Confirming 1234 南街.".to_string(),
        1_000,
        Vec::new(),
    );
    assert_eq!(
        scoring::evaluate(&unicode_sc, &unicode_bad)
            .items
            .iter()
            .find(|i| i.id == "address_verified")
            .expect("address_verified")
            .machine_result,
        ItemStatus::Fail,
        "wrong Unicode street name must fail verification"
    );

    let mut ste_sc = chest.clone();
    ste_sc
        .facts
        .iter_mut()
        .find(|f| f.id == "address")
        .expect("address fact")
        .value = callcraft_core::scenario::FactValue::Text("1234 Ste Marie Lane".to_string());
    let mut ste_bad = callcraft_core::session::Session::new(&ste_sc, "test", started_at());
    ste_bad.add_utterance(
        callcraft_core::session::Speaker::Caller,
        "1234 Ste Marie Lane".to_string(),
        0,
        vec!["address".to_string()],
    );
    ste_bad.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Confirming 1234 Marie Lane.".to_string(),
        1_000,
        Vec::new(),
    );
    assert_eq!(
        scoring::evaluate(&ste_sc, &ste_bad)
            .items
            .iter()
            .find(|i| i.id == "address_verified")
            .expect("address_verified")
            .machine_result,
        ItemStatus::Fail,
        "'Ste' in street name 'Ste Marie Lane' must not be dropped"
    );

    // Unrelated words ("strapped", "nonsmoker", "Do you smoke?", "begun", "one last time") must not pass.
    let mut fire_sub = callcraft_core::session::Session::new(&fire, "test", started_at());
    fire_sub.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "We are strapped for time. Is there a nonsmoker there? Do you smoke?".to_string(),
        0,
        Vec::new(),
    );
    let eval = scoring::evaluate(&fire, &fire_sub);
    assert_eq!(
        eval.items
            .iter()
            .find(|i| i.id == "occupants_accounted")
            .expect("occupants_accounted")
            .machine_result,
        ItemStatus::Fail,
        "'strapped' must not trigger 'trapped'"
    );
    assert_eq!(
        eval.items
            .iter()
            .find(|i| i.id == "fire_nature")
            .expect("fire_nature")
            .machine_result,
        ItemStatus::Fail,
        "'nonsmoker' / 'Do you smoke?' must not trigger fire_nature"
    );

    let mut welfare_sub = callcraft_core::session::Session::new(&welfare, "test", started_at());
    welfare_sub.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Has the meeting begun? When did you call? I will repeat the number one last time."
            .to_string(),
        0,
        Vec::new(),
    );
    let eval = scoring::evaluate(&welfare, &welfare_sub);
    assert_eq!(
        eval.items
            .iter()
            .find(|i| i.id == "safety_weapons_checked")
            .expect("safety_weapons_checked")
            .machine_result,
        ItemStatus::Fail,
        "'begun' must not trigger 'gun'"
    );
    assert_eq!(
        eval.items
            .iter()
            .find(|i| i.id == "last_seen_checked")
            .expect("last_seen_checked")
            .machine_result,
        ItemStatus::Fail,
        "'When did you call?' must not trigger last_seen_checked"
    );

    // Empty, empty-matching, zero-width, and multi-kind anchors must never auto-pass.
    for pattern in ["", "(?i)(address|)", "(?i)()", r"\b"] {
        let mut custom = scenario();
        custom.rubric.items[0].anchors = Some(callcraft_core::scenario::Anchors {
            any_of: vec![callcraft_core::scenario::Anchor {
                transcript_regex: Some(pattern.to_string()),
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut hello_session =
            callcraft_core::session::Session::new(&custom, "test", started_at());
        hello_session.add_utterance(
            callcraft_core::session::Speaker::Trainee,
            "Hello.".to_string(),
            0,
            Vec::new(),
        );
        let eval = scoring::evaluate(&custom, &hello_session);
        assert_eq!(
            eval.items[0].machine_result,
            ItemStatus::Fail,
            "pattern '{pattern}' must not auto-pass"
        );
    }

    let mut multi_kind = scenario();
    multi_kind.rubric.items[0].anchors = Some(callcraft_core::scenario::Anchors {
        any_of: vec![callcraft_core::scenario::Anchor {
            transcript_regex: Some("(?i)hello".to_string()),
            event: Some("priority_marked".to_string()),
            ..Default::default()
        }],
        ..Default::default()
    });
    let mut mk_session = callcraft_core::session::Session::new(&multi_kind, "test", started_at());
    mk_session.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Hello.".to_string(),
        0,
        Vec::new(),
    );
    assert_eq!(
        scoring::evaluate(&multi_kind, &mk_session).items[0].machine_result,
        ItemStatus::Fail,
        "multi-kind anchor must not ignore its event requirement"
    );

    // Combined any_of + all_of must require all_of rather than silently ignoring it.
    let mut mixed = scenario();
    mixed.rubric.items[0].anchors = Some(callcraft_core::scenario::Anchors {
        any_of: vec![callcraft_core::scenario::Anchor {
            transcript_regex: Some("(?i)hello".to_string()),
            ..Default::default()
        }],
        all_of: vec![callcraft_core::scenario::Anchor {
            event: Some("priority_marked".to_string()),
            ..Default::default()
        }],
        ..Default::default()
    });
    let mut mixed_session = callcraft_core::session::Session::new(&mixed, "test", started_at());
    mixed_session.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Hello.".to_string(),
        0,
        Vec::new(),
    );
    let eval = scoring::evaluate(&mixed, &mixed_session);
    assert_eq!(
        eval.items[0].machine_result,
        ItemStatus::Fail,
        "missing all_of anchor must not be ignored when any_of matches"
    );
}

#[test]
fn human_override_requires_observable_evidence_and_preserves_machine_result() {
    let scenario = scenario();
    let mut session = callcraft_core::session::Session::new(&scenario, "test", started_at());
    session.add_utterance(
        callcraft_core::session::Speaker::Caller,
        "555-0142".to_string(),
        0,
        vec!["callback".to_string()],
    );
    // Spoken-out digits missed by numeric digit matcher, observable in transcript as u2.
    session.add_utterance(
        callcraft_core::session::Speaker::Trainee,
        "Got it, five five five zero one four two, correct?".to_string(),
        1_000,
        Vec::new(),
    );
    let eval = scoring::evaluate(&scenario, &session);
    let log = to_jsonl(&session, &scenario);
    let context = report::RunContext::direct("test-sha");
    let mut built = report::build(&scenario, &session, eval, &log, &context);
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

    // Positive override citing the supporting spoken-digit utterance u2 succeeds.
    callcraft_core::apply_override(
        &mut built,
        callcraft_core::HumanOverride {
            item_id: "callback_verified".to_string(),
            result: ItemStatus::Pass,
            by: "Sgt. Rivera".to_string(),
            at: "2026-12-23T20:00:00Z".to_string(),
            evidence: vec!["u2".to_string()],
            note: Some("Trainee confirmed 555-0142 using spoken words in u2".to_string()),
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
    assert!(item.evidence.contains(&"u2".to_string()));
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
