use std::path::PathBuf;

use callcraft_core::validate::validate_yaml;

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
fn valid_fixtures_validate() {
    for relative in [
        "examples/chest-pain-001.scenario.yaml",
        "examples/structure-fire-001.scenario.yaml",
        "examples/welfare-check-001.scenario.yaml",
        "fixtures/valid/minimal.yaml",
    ] {
        let text = read(relative);
        let validated = validate_yaml(&text, true).expect(relative);
        assert!(!validated.scenario.id.is_empty());
        assert!(
            validated.warnings.is_empty(),
            "{relative} should have no content-policy warnings, got {:?}",
            validated.warnings
        );
    }
}

#[test]
fn invalid_fixtures_are_rejected() {
    for relative in [
        "fixtures/invalid/bad-format.yaml",
        "fixtures/invalid/missing-rubric.yaml",
        "fixtures/invalid/duplicate-fact-ids.yaml",
        "fixtures/invalid/unknown-utterance-fact.yaml",
        "fixtures/invalid/yaml-deep-nesting.yaml",
        "fixtures/invalid/yaml-alias-bomb.yaml",
    ] {
        let text = read(relative);
        assert!(
            validate_yaml(&text, false).is_err(),
            "{relative} should fail"
        );
    }
}

#[test]
fn content_policy_warns_and_strict_rejects() {
    let text = read("fixtures/invalid/real-phone.yaml");
    let validated = validate_yaml(&text, false).expect("schema-valid, policy-warning");
    assert!(
        validated
            .warnings
            .iter()
            .any(|warning| warning.contains("555-01xx")),
        "expected a content-policy warning"
    );

    let error = validate_yaml(&text, true).expect_err("strict mode rejects");
    assert!(error.to_string().contains("555-01xx"));
}

#[test]
fn rejects_empty_anchors() {
    let empty_object = r#"
format: callcraft-scenario/v0.1
id: empty-anchors-001
title: Empty Anchors Object
version: 1.0.0
license: CC-BY-4.0
language: en-US
persona:
  display_name: Sam
facts:
  - id: address
    value: "1234 Example Lane"
    disclosure: on_question
    triggers: [address]
rubric:
  items:
    - id: address_asked
      description: Asks for the address
      critical: true
      anchors: {}
safety:
  disclaimer: "Training simulation."
"#;
    assert!(
        validate_yaml(empty_object, false).is_err(),
        "anchors: {{}} must fail validation"
    );

    let empty_any_of = r#"
format: callcraft-scenario/v0.1
id: empty-any-of-001
title: Empty Any Of
version: 1.0.0
license: CC-BY-4.0
language: en-US
persona:
  display_name: Sam
facts:
  - id: address
    value: "1234 Example Lane"
    disclosure: on_question
    triggers: [address]
rubric:
  items:
    - id: address_asked
      description: Asks for the address
      critical: true
      anchors:
        any_of: []
safety:
  disclaimer: "Training simulation."
"#;
    assert!(
        validate_yaml(empty_any_of, false).is_err(),
        "anchors: {{ any_of: [] }} must fail validation"
    );

    let empty_regex = r#"
format: callcraft-scenario/v0.1
id: empty-regex-001
title: Empty Regex Anchor
version: 1.0.0
license: CC-BY-4.0
language: en-US
persona:
  display_name: Sam
facts:
  - id: address
    value: "1234 Example Lane"
    disclosure: on_question
    triggers: [address]
rubric:
  items:
    - id: address_asked
      description: Asks for the address
      critical: true
      anchors:
        any_of:
          - transcript_regex: ""
safety:
  disclaimer: "Training simulation."
"#;
    assert!(
        validate_yaml(empty_regex, false).is_err(),
        "empty transcript_regex must fail validation"
    );

    let blank_regex = empty_regex.replace("transcript_regex: \"\"", "transcript_regex: \"   \"");
    assert!(
        validate_yaml(&blank_regex, false).is_err(),
        "whitespace-only transcript_regex must fail validation"
    );

    let empty_event = empty_regex.replace("transcript_regex: \"\"", "event: \"\"");
    assert!(
        validate_yaml(&empty_event, false).is_err(),
        "empty event anchor must fail validation"
    );

    let matches_empty_alt = empty_regex.replace(
        "transcript_regex: \"\"",
        "transcript_regex: \"(?i)(address|)\"",
    );
    assert!(
        validate_yaml(&matches_empty_alt, false).is_err(),
        "regex matching empty text (?i)(address|) must fail validation"
    );

    let matches_empty_group =
        empty_regex.replace("transcript_regex: \"\"", "transcript_regex: \"(?i)()\"");
    assert!(
        validate_yaml(&matches_empty_group, false).is_err(),
        "regex matching empty text (?i)() must fail validation"
    );

    let mixed_groups = r#"
format: callcraft-scenario/v0.1
id: mixed-groups-001
title: Mixed Anchor Groups
version: 1.0.0
license: CC-BY-4.0
language: en-US
persona:
  display_name: Sam
facts:
  - id: address
    value: "1234 Example Lane"
    disclosure: on_question
    triggers: [address]
rubric:
  items:
    - id: address_asked
      description: Asks for the address
      critical: true
      anchors:
        any_of:
          - transcript_regex: "(?i)address"
        all_of:
          - event: priority_marked
safety:
  disclaimer: "Training simulation."
"#;
    assert!(
        validate_yaml(mixed_groups, false).is_err(),
        "mixing any_of and all_of must fail validation"
    );

    let zero_width = empty_regex.replace("transcript_regex: \"\"", "transcript_regex: \"\\\\b\"");
    assert!(
        validate_yaml(&zero_width, false).is_err(),
        "zero-width regex \\b must fail validation"
    );

    let zero_width_alt = empty_regex.replace(
        "transcript_regex: \"\"",
        "transcript_regex: \"(?i)\\\\b(hello|)\"",
    );
    assert!(
        validate_yaml(&zero_width_alt, false).is_err(),
        "zero-width alternative (?i)\\b(hello|) must fail validation"
    );

    let zero_width_underscore = empty_regex.replace(
        "transcript_regex: \"\"",
        "transcript_regex: \"\\\\b([a-z0-9]+|)\"",
    );
    assert!(
        validate_yaml(&zero_width_underscore, false).is_err(),
        "zero-width alternative \\b([a-z0-9]+|) must fail validation"
    );

    for assertion in ["\\\\<", "\\\\>", "\\\\b{start}", "\\\\b{end-half}"] {
        let candidate = empty_regex.replace(
            "transcript_regex: \"\"",
            &format!("transcript_regex: \"{assertion}\""),
        );
        assert!(
            validate_yaml(&candidate, false).is_err(),
            "standalone assertion {assertion} must fail validation"
        );
    }

    let multi_kind_anchor = r#"
format: callcraft-scenario/v0.1
id: multi-kind-anchor-001
title: Multi Kind Anchor
version: 1.0.0
license: CC-BY-4.0
language: en-US
persona:
  display_name: Sam
facts:
  - id: address
    value: "1234 Example Lane"
    disclosure: on_question
    triggers: [address]
rubric:
  items:
    - id: address_asked
      description: Asks for the address
      critical: true
      anchors:
        any_of:
          - transcript_regex: "(?i)hello"
            event: priority_marked
safety:
  disclaimer: "Training simulation."
"#;
    assert!(
        validate_yaml(multi_kind_anchor, false).is_err(),
        "anchor combining transcript_regex and event must fail validation"
    );
}

#[test]
fn validates_second_element_of_utterance_pair() {
    let base = read("fixtures/valid/minimal.yaml").replace("\r\n", "\n");

    let valid_repeat = base.replace(
        "- transcript_regex: \"(?i)address\"",
        "- utterance_pair: [caller_address, trainee_address_repeat]",
    );
    assert_ne!(valid_repeat, base);
    validate_yaml(&valid_repeat, false).expect("valid repeat pair should pass");

    let valid_confirm = base.replace(
        "- transcript_regex: \"(?i)address\"",
        "- utterance_pair: [caller_address, trainee_address_confirm]",
    );
    assert_ne!(valid_confirm, base);
    validate_yaml(&valid_confirm, false).expect("valid confirm pair should pass");

    let bad_second = base.replace(
        "- transcript_regex: \"(?i)address\"",
        "- utterance_pair: [caller_address, anything]",
    );
    assert_ne!(bad_second, base);
    assert!(
        validate_yaml(&bad_second, false).is_err(),
        "utterance_pair with non-trainee second element must fail"
    );

    let unknown_second_fact = base.replace(
        "- transcript_regex: \"(?i)address\"",
        "- utterance_pair: [caller_address, trainee_nonexistent_repeat]",
    );
    assert_ne!(unknown_second_fact, base);
    assert!(
        validate_yaml(&unknown_second_fact, false).is_err(),
        "utterance_pair second element referencing unknown fact must fail"
    );
}

#[test]
fn rejects_utterance_pair_targeting_non_verifiable_fact() {
    let yaml = r#"
format: callcraft-scenario/v0.1
id: non-verifiable-001
title: Non-verifiable Fact Target
version: 1.0.0
license: CC-BY-4.0
language: en-US
persona:
  display_name: Sam
facts:
  - id: address
    value: "1234 Example Lane"
    disclosure: on_question
    triggers: [address]
    verifiable: false
rubric:
  items:
    - id: address_verified
      description: Confirms the address
      critical: true
      anchors:
        any_of:
          - utterance_pair: [caller_address, trainee_address_repeat]
safety:
  disclaimer: "Training simulation."
"#;
    let err = validate_yaml(yaml, false).expect_err("non-verifiable fact must fail");
    assert!(err.to_string().contains("verifiable: false"));
}

#[test]
fn preserves_unknown_nested_fields_on_yaml_round_trip() {
    let yaml = r#"
format: callcraft-scenario/v0.1
id: nested-extra-001
title: Nested Extra Preservation
version: 1.0.0
license: CC-BY-4.0
language: en-US
future_top_level: kept
persona:
  display_name: Sam
  notes: "speaks softly"
facts:
  - id: address
    value: "1234 Example Lane"
    disclosure: on_question
    triggers: [address]
    confidence: 0.95
timeline:
  - at_seconds: 0
    caller_state: calm
    mood_code: steady
rubric:
  scoring: checklist
  rubric_meta: v2
  items:
    - id: address_asked
      description: Asks for the address
      critical: true
      weight: 2
      anchors:
        group_note: keep_me
        any_of:
          - transcript_regex: "(?i)address"
            anchor_note: keep_anchor
geography:
  pack: synthetic
  region: north
safety:
  disclaimer: "Training simulation."
  reviewed_by: committee
"#;

    let first = validate_yaml(yaml, false).expect("validates with nested extras");
    let rendered = callcraft_core::render_yaml(&first.scenario).expect("renders yaml");
    let second = validate_yaml(&rendered, false).expect("round-trip validates");

    assert_eq!(second.scenario.extra["future_top_level"], "kept");
    assert_eq!(second.scenario.persona.extra["notes"], "speaks softly");
    assert_eq!(second.scenario.facts[0].extra["confidence"], 0.95);
    assert_eq!(second.scenario.timeline[0].extra["mood_code"], "steady");
    assert_eq!(second.scenario.rubric.extra["rubric_meta"], "v2");
    assert_eq!(second.scenario.rubric.items[0].extra["weight"], 2);
    let anchors = second.scenario.rubric.items[0]
        .anchors
        .as_ref()
        .expect("anchors");
    assert_eq!(anchors.extra["group_note"], "keep_me");
    assert_eq!(anchors.any_of[0].extra["anchor_note"], "keep_anchor");
    assert_eq!(
        second.scenario.geography.as_ref().expect("geo").extra["region"],
        "north"
    );
    assert_eq!(second.scenario.safety.extra["reviewed_by"], "committee");
}
