# Roadmap

Living document. **Every slice PR updates this file** and links the issues it
closes. Granular work stays in GitHub issues; this page owns direction, status,
and the decisions that should not live only in chat.

Last updated: 2026-12-23.

## Product thesis

Callcraft is a free, MIT-licensed alternative to closed 911 dispatcher training
simulators. The product is the **open scenario, rubric, and agency-pack
format**; the repo is the reference implementation. Agency content stays local
and agency-owned. The AI is a swappable adapter, not the product.

Non-goals: live CAD integration, live-call or CJI handling, certification
claims, reproducing vendor protocol text, telemetry, or cloud storage by
default.

## Now

### Pilot instrument — ready for partner run

The advisor review on 2026-11-16 moved pilot instrumentation ahead of library
discovery and further content features. The core instrumentation is now built;
what remains is running the 30-day pilot and capturing stopwatch authoring notes.

- [x] Human override capture for checklist items, stored with the report.
- [x] Blind human grading mode and machine-vs-human agreement calculation.
- [x] Real provider cost accounting instead of hardcoded `$0.00`.
- [x] Live stage-latency measurement in reports.
- [x] Persisted local session records with a trainee label or pseudonym.
- [x] Event evidence timestamps and a single-screen hideable observer margin
  (a trainer-only two-window observer split remains tracked as a follow-up to
  prevent trainee self-attestation on shared screens).
- [x] A trainer-safe phrase-list anchor editor; raw regex moves to an advanced
  path.
- [ ] Authoring stopwatch notes in the pilot log.

Explicitly not now: more pack features, provider/OAuth expansion, SOP
extraction, library search/tags, CSV, geography picker, or client polish.

## Shipped

### Format and runner foundation

- `callcraft-scenario/v0.1` schema, semantic validation, content-policy lint.
- Deterministic caller restricted to the closed fact base.
- Session transcript, observable checklist anchors, critical items, evidence,
  JSON reports, byte-identical replay, stage latencies.
- CLI: `validate`, `demo`, `sim`, `serve`, `pack validate`.

### Desktop and voice

- Tauri 2 shell on a loopback server, per-launch token, Host checks.
- STT/TTS adapter registries: OpenAI-compatible, OpenAI, whisper.cpp,
  ElevenLabs, Deepgram, Piper shim.
- LLM caller decision contract (fact ids and style only, server-rendered words)
  with provider registry, keychain-backed settings, timeouts, breaker,
  caller-integrity checks, byte-safe report latency.

### Security and provider hardening

- Exact Host matching, header-only tokens, HTTPS/private-network enforcement,
  origin-bound keys, env key binding, fail-closed provider ids.
- Split drift vs adapter failures, per-session turn serialization, stage
  budgets, typed STT/TTS APIs, unified config builders.
- Consolidated PR #21; issue #10.

### Client: Logbook

- Prepare / Author / Settings utility pages, dedicated Run workspace, Review
  beside the log.
- Paper-light default with a dim token set, ruled transcript, observer marks,
  evidence links, responsive 1280/800 layouts, accessibility repairs.
- Design record: [DESIGN.md](DESIGN.md).
- Consolidated PR #22.

### Pack management and agency profile

- Pack creation with id, display name, visibility, license, owner agency, and
  contact.
- Pack settings/display-name edits; pack ids stay immutable.
- Multi-pack Save target in Author; library pack switcher.
- Empty and error pack states in the library.


### Approval and immutable content identity

- Hash-bound `approvals.yaml` ledger: `draft`, `approved`, `retired`, `by`, `at`,
  note, imported marker.
- Approval survives an identical save; a real edit returns to draft.
- Approved-only pack starts; raw YAML stays Test drive marked UNAPPROVED.
- Reports stamp `scenario_sha256`, `pack_id`, `pack_version`, `approval`.
- Imported approvals are carried only on hash match and only when explicitly
  accepted.
- Explicit YAML parser budgets plus alias-amplification and deep-nesting
  fixtures.
- Consolidated PR #23; issue #14.

### Agency packs

- `callcraft-pack/v0.1` manifest, OS-local store, Save to pack, scenario
  library, pack-scoped start, `callcraft pack validate`.
- Consolidated PR #23; [PACKS.md](PACKS.md).
- Checksummed zip export, two-step import review, install/replace, backup and
  rollback, zip-safety caps.

### Release and contributor workflow

- Tagged release workflow (`.github/workflows/release.yml`) building Linux,
  macOS, and Windows CLI binaries, the Windows desktop shell, bundled
  `examples/` and `scripts/`, per-target `cargo-tree-*.txt` inventories, and
  `SHA256SUMS.txt`.
- Structured GitHub issue templates (bug report, synthetic scenario proposal,
  feature/adapter proposal) enforcing the content-policy boundary.
- Contributor onboarding guide (`CONTRIBUTING.md`) and updated `README.md`
  quickstart with starter examples across medical, fire, and police
  (`chest-pain-001`, `structure-fire-001`, `welfare-check-001`) plus
  multi-example selection in Prepare, Author, and `callcraft demo`.

### Core, UI, and hygiene bug sweep

- Enforced `utterance_pair` element-2 validation/scoring (`#44`), rejected
  empty `anchors` (`#45`), preserved unknown nested YAML fields on round-trip
  (`#46`), and enforced `fact.verifiable: false` (`#47`).
- Made transcript updates additive in the Logbook UI (`#48`), stopped active
  `MediaRecorder` / microphone streams on session exit (`#49`), and reported
  real keyring initialization state in `GET /api/providers` (`#50`).
- Removed unused workspace dependencies from `Cargo.toml` and reconciled stale
  CI/pack docs (`docs/DEPENDENCY-POLICY.md`, `docs/PACKS.md`).

### Pilot instrument

- Human override capture (`apply_override`, `POST /api/records/{id}/override`),
  stored with the report without overwriting deterministic `machine_result`.
- Blind human grading mode (`compute_agreement`, `POST /api/records/{id}/blind-grade`)
  and aggregate pilot agreement metrics (`GET /api/records`) hiding machine
  scores until human grades are submitted.
- Persisted local session records under OS local-data (`sessions/`, no audio)
  with optional trainee label/pseudonym and Saved sessions list in Prepare.
- Provider cost estimation (`cost.rs`) for remote LLM/STT/TTS providers plus
  live `caller_llm`, `stt`, `turn`, and `tts` stage latencies in reports.
- Timestamped event evidence (`event_records`) linking Debrief chips to log
  rows, a single-screen hideable observer margin in live sessions, and
  trainer-safe phrase-list anchor editing in Author (with raw regex under
  Advanced regex).

## Next

Ordered, not dated.

1. **Bulk ingestion**: CSV templates for facts, rubric items, and geography;
   scenario migration from other instances. No SOP content in the public repo.
2. **Geography packs**: local CSV/YAML geography, placeholders/references, an
   authoring picker. Real geography stays in private packs.
3. **Discovery**: search/tags/status filters in the library.
4. **SOP extraction (gated)**: only after the pilot proves authoring time.
   Paraphrased rubric suggestions with page/section citations, accepted one at
   a time, draft by default, local-first, never vendor-owned protocol text.
5. **Pilot hardening**: Windows installer/signing, native file dialog, backup
   restore drill, pilot measurements.

Deferred until there is a real commons: pack signing and a shared registry.
Cloud sync is not planned; packs are files.

## Pilot gate

The 30-day pilot in [PILOT-30-DAY.md](../PILOT-30-DAY.md) decides whether this
becomes a product. All must hold:

1. Three scenarios authored by trainers from their own SOPs, each under 60
   minutes, no engineer present.
2. Machine checklist agrees with blind human grading on at least 85% of items;
   every critical item agrees.
3. A pack exports, imports on a second instance, and diffs readably in git.
4. Cost and latency measured and published: under $1/session and under 1.5s p50
   round trip.
5. The training officer asks to keep using it unprompted.

## Decisions

| Date | Decision | Where |
|---|---|---|
| 2026-11-15 | Scenario/rubric format is the product; adapters are swappable | [SPEC-scenario-format.md](../SPEC-scenario-format.md) |
| 2026-11-15 | Client motif is Logbook: paper-light, ruled record, no console cosplay | [DESIGN.md](DESIGN.md) |
| 2026-11-15 | Packs are directories; zip is transport, not the source of truth | [PACKS.md](PACKS.md) |
| 2026-11-15 | Approval binds to stored file SHA-256; edits return to draft | [PACKS.md](PACKS.md) |
| 2026-11-15 | Import supports install/replace only; no field-level merge | [PACKS.md](PACKS.md) |
| 2026-11-15 | `sources/` never exports; vendor protocol text is not ingested | [PACKS.md](PACKS.md) |
| 2026-11-15 | Reports identify exact scenario bytes, pack version, and approval | [SPEC-scenario-format.md](../SPEC-scenario-format.md) |
| 2026-11-15 | Untrusted YAML parses under explicit event, depth, alias, and size budgets | `validate.rs` |
| 2026-11-16 | Pilot instrument before more content features; approvals and packs stop here for now | Advisor review |
| 2026-11-16 | Review stack collapsed to foundation, client, and packs branches | PRs #21–#23 |
| 2026-12-23 | `baseline` ruleset updated (no `review-settled` or `CODEOWNERS` block; Conary OIDC attestation in `ci.yml`); tagged releases ship binaries + bundled examples/scripts + per-target `cargo-tree-*.txt` | `#24`, `.github/workflows/release.yml` |

## Keeping this current

- A slice is not done until its roadmap section and issue links are updated in
  the same PR.
- New direction goes in **Decisions** before implementation, not only in a
  conversation.
- Completed work moves from **Now/Next** to **Shipped** with its PR and design
  doc links.
- [PR template](../.github/PULL_REQUEST_TEMPLATE.md) includes the roadmap check.
