# Callcraft

Callcraft is an open scenario and rubric format for 911 dispatcher training,
and its reference implementation: a validator, a deterministic text and voice
runner, a checklist scorer, a loopback server with a web UI, and a Tauri
desktop shell. [README.md](README.md) says what it does and how to run it.

<!-- house:rules v1 begin. Copied from FieldmouseWorks/burrow house/rules.md, verbatim. Change it there, not here: burrow's house sync rewrites everything between these markers. -->
## House rules

Repo-specific sections add to these and win where they are more specific.

- Fix root causes, not symptoms: avoid shims, silent fallbacks, or untracked half-migrations, and delete replaced paths in the same change.
- Extend existing shared code and docs instead of duplicating them; link to a fact's single home rather than restating it.
- Prefer making mistakes impossible in code, types, tests, or checks over adding more prose rules.
- Report only checks you actually ran and their results; keep local and CI results separate. New checks should be proven to fail on the bug they target.
- Keep going on authorized work without re-asking for what was already asked.
- Never commit secrets, tokens, personal data, or anything listed under this file's `Private` section.
- Use `Closes #N` only when an issue is fully done; otherwise `Refs #N`.

Preferences enforced by CI's house check (if a PR needs an exception, CI will ask for the matching `Why ...:` line in the PR body):
- Rust by default for durable tools, scripts, and services unless the platform picks the language.
- Event-driven over timers/cron; keep code files modular (1,000 non-test lines backstop) and `AGENTS.md` concise as a map (100 own lines backstop).
- No model names in tracked files.

### Commits

Use `area: plain sentence` (lowercase after the colon, no trailing period, no `feat:`/`fix:`). PR titles use the same format. Keep the machine's git identity so commits stay verified.
<!-- house:rules end -->

## Layout

| Path | What |
|---|---|
| `crates/callcraft-core/` | schema types, deterministic caller, scoring, reports (pure) |
| `crates/callcraft-server/` | loopback HTTP API, static UI hosting, providers, packs |
| `crates/callcraft-cli/` | the `callcraft` binary: validate, demo, sim, serve, pack |
| `crates/callcraft-app/` | Tauri desktop shell (Windows first for the pilot) |
| `web/` | the static UI, no Node build |
| `schemas/`, `SPEC-scenario-format.md` | the scenario format |
| `examples/`, `scripts/`, `fixtures/` | synthetic scenario, trainee scripts, valid/invalid corpus |

Where each subject lives: direction, status and decisions in
[docs/ROADMAP.md](docs/ROADMAP.md); dependencies and CI gates in
[docs/DEPENDENCY-POLICY.md](docs/DEPENDENCY-POLICY.md); the client in
[docs/DESIGN.md](docs/DESIGN.md); packs in [docs/PACKS.md](docs/PACKS.md);
providers and voice in [docs/PROVIDERS.md](docs/PROVIDERS.md),
[docs/SPEECH-PROVIDERS.md](docs/SPEECH-PROVIDERS.md),
[docs/VOICE-ADAPTERS.md](docs/VOICE-ADAPTERS.md) and
[docs/LLM-CALLER.md](docs/LLM-CALLER.md); CodeQL test-alert dismissals in
[docs/CODEQL.md](docs/CODEQL.md).

## Build and check

- `nix develop` gives the toolchain `rust-toolchain.toml` pins, with the GTK
  and WebKitGTK libraries the desktop shell links on Linux.
- `nix flake check` is the gate CI runs: rustfmt, clippy on every target of
  the whole workspace with warnings as errors, the workspace's tests, and a
  secrets scan.
- `ci.yml` adds what the flake can't hold: `cargo audit` and `cargo deny
  check` (they fetch advisories), and the Windows build of the desktop shell.

## Project rules

- Every slice PR updates [docs/ROADMAP.md](docs/ROADMAP.md).
- The README's content policy holds: no agency content, no PII or CJI, no
  real call audio or transcripts. Public examples use synthetic people and
  555-01xx phone numbers.

## Private

Agency packs and anything derived from an agency's scenarios, SOPs or
geography stay local and never enter the repo, as do provider API keys.

<!-- house:prs v1 begin. Copied from FieldmouseWorks/burrow house/prs.md, verbatim. Change it there, not here: burrow's house sync rewrites everything between these markers. -->
## Pull requests

- One task, one PR: finish the task and open one ready-for-review PR (never draft, no stacks). Pipeline or rule changes land in their own PR first.
- Leave merging to the steward (or `conaryd` where configured): once review is clean, all threads are resolved, and CI is green, it merges automatically. Answer every finding, push fixes or explain why not, and resolve the thread.
- Leave a red default branch to the steward unless the pipeline's stuck issue says its jobs gave up (then fix from `autoland/red-<commit>`).
<!-- house:prs end -->

## Code Review Rules

<!-- house:review v1 begin. Copied from FieldmouseWorks/burrow house/review.md, verbatim. Change it there, not here: burrow's house sync rewrites everything between these markers. -->
For reviewers, the review bot included. Flag as P1:

- a change that makes a check pass without fixing the thing it checks
- tests or checks weakened, skipped or deleted to get green
- secrets, tokens or personal data in the diff or the logs it adds
- behavior changed beyond what the PR says it does
<!-- house:review end -->
- agency content, real PII or CJI, real call audio or transcripts, or a
  public example phone number outside 555-01xx
- the caller saying anything outside the scenario's closed fact base, or a
  rubric item scored on something not observable in the transcript or events
- the server listening beyond loopback, an API route without the per-launch
  token, or an API key sent anywhere but the OS keychain and its provider
- a non-loopback provider endpoint reached over plain HTTP without the
  explicit opt-in
- telemetry, or agency data uploaded or stored outside the local machine
