# Contributing to Callcraft

Thanks for considering a contribution. Callcraft's product is the open
scenario and rubric format (`SPEC-scenario-format.md`); this repository is the
reference implementation (validator, deterministic text/voice runner, checklist
scorer, loopback server + static Logbook UI, and Tauri desktop shell).

Before you start, read:

- [README.md](README.md) — what Callcraft does and how to run it
- [SPEC-scenario-format.md](SPEC-scenario-format.md) — format design principles
- [docs/ROADMAP.md](docs/ROADMAP.md) — current direction, shipped work, and non-goals
- [docs/DESIGN.md](docs/DESIGN.md) — Logbook UI principles

## Content policy (strict)

Every file in this public repository must satisfy:

- **No agency content.** Never commit an agency's SOPs, real geography packs,
  or vendor protocol text (MPDS, ProQA, APCO).
- **No PII, no CJI, no real call material.** Public examples use synthetic
  people, fictional addresses/landmarks, and phone numbers in the `555-01xx`
  range.
- Public example scenarios are licensed **CC BY 4.0**; code is **MIT**.

Run `cargo run -p callcraft-cli -- validate --strict <file>` on any scenario
you add or edit.

## Local development setup

Install the Rust toolchain pinned by [rust-toolchain.toml](rust-toolchain.toml)
(stable Rust with `rustfmt` and `clippy`). No Node.js toolchain is required —
the UI in `web/` is static HTML, CSS, and vanilla JavaScript embedded by
`callcraft-server`.

### Fast loop (core, server, CLI, web UI)

The workspace `default-members` exclude the Tauri desktop shell so you can
build and test without desktop system libraries:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

To run the local Logbook UI while editing `web/` or `crates/callcraft-server`:

```bash
cargo run -p callcraft-cli -- serve
```

Open the printed loopback URL (which includes the per-launch token). Note that
`web/` assets are embedded into `callcraft-server` at compile time via
`include_str!`, so restart `callcraft serve` after editing files in `web/`.

### Full workspace including the Tauri desktop shell (`callcraft-app`)

On Linux, install the GTK and WebKitGTK development packages first:

```bash
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libglib2.0-dev libssl-dev
```

Then run the Rust workspace checks locally:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

CI (`.github/workflows/ci.yml` and `.github/workflows/house.yml`) additionally
runs `cargo audit`, `cargo deny check`, the Windows release build of
`callcraft-app`, and the house rules checks (PR title format and 1,000
non-test-line file cap).

## Ways to contribute

### 1. Synthetic example scenarios (great first contribution)

1. Copy one of the examples in `examples/` (`chest-pain-001`,
   `structure-fire-001`, or `welfare-check-001`).
2. Author a closed fact base (`facts`) and observable checklist anchors
   (`rubric.items`) — no tone or empathy scoring.
3. Add matching good and bad trainee scripts under `scripts/`.
4. Validate strictly and run both scripts:

```bash
cargo run -p callcraft-cli -- validate --strict examples/<your-scenario>.scenario.yaml
cargo run -p callcraft-cli -- sim examples/<your-scenario>.scenario.yaml --script scripts/<your-good>.yaml
cargo run -p callcraft-cli -- sim examples/<your-scenario>.scenario.yaml --script scripts/<your-bad>.yaml
```

5. Add your scenario to the validation and behaviour test suites in
   `crates/callcraft-core/tests/`.

### 2. Code, UI, and tests

Repository layout:

| Path | Responsibility |
|---|---|
| `crates/callcraft-core/` | Schema types, validation, deterministic caller, scoring, reports (pure library) |
| `crates/callcraft-server/` | Loopback HTTP API, packs store/transport, LLM caller, speech & provider registries |
| `crates/callcraft-cli/` | `callcraft` CLI (`validate`, `demo`, `sim`, `serve`, `pack`) |
| `crates/callcraft-app/` | Tauri 2 desktop shell wrapping the loopback server |
| `web/` | Static Logbook UI (`index.html`, `styles.css`, `app.js`, `author.js`, `library.js`, `settings.js`) |
| `schemas/` | JSON Schema (`scenario.v0.1.schema.json`) |

### 3. Provider and speech adapters

- Caller LLM providers live in `crates/callcraft-server/src/providers/`
  (documented in [docs/PROVIDERS.md](docs/PROVIDERS.md) and
  [docs/LLM-CALLER.md](docs/LLM-CALLER.md)).
- Speech-to-text and text-to-speech adapters live in
  `crates/callcraft-server/src/speech/`
  (documented in [docs/SPEECH-PROVIDERS.md](docs/SPEECH-PROVIDERS.md) and
  [docs/VOICE-ADAPTERS.md](docs/VOICE-ADAPTERS.md)).

## Architectural invariants

Pull requests are reviewed against these hard boundaries:

1. **Closed fact base:** the caller may never invent facts outside the scenario.
2. **Observable scoring only:** rubric anchors match transcript text, utterance
   pairs, or recorded events — never LLM vibe/tone scoring.
3. **Local-first security:** the server binds to loopback only, every API route
   requires the per-launch token header (`X-Callcraft-Token`), API keys live
   only in the OS keychain, non-loopback provider endpoints require HTTPS, and
   there is no telemetry or cloud upload.
4. **Modularity:** keep code files under 1,000 non-test lines (enforced by CI's
   `house/file-size` check).
5. **Dependencies:** latest stable pinned in `Cargo.lock`, checked by
   `cargo audit` and `cargo deny check` (see [docs/DEPENDENCY-POLICY.md](docs/DEPENDENCY-POLICY.md)).

## Commit and PR conventions

- **One task, one PR.** Keep changes focused and ready for review.
- **Commit and PR title format:** `area: plain sentence` (lowercase after the
  colon, no trailing period, no `feat:`/`fix:` prefix). Examples:
  - `core: validate utterance_pair target facts`
  - `examples: add synthetic brush fire scenario`
  - `web: preserve event rows across text turns`
- **Tests:** include tests that fail without your fix and pass with it.
- **Roadmap:** feature and slice PRs update [docs/ROADMAP.md](docs/ROADMAP.md).
- **Security issues:** report privately via [SECURITY.md](SECURITY.md), never in
  a public issue or PR.
