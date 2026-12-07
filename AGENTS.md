# WhatsApp-Rust

Rust implementation of the WhatsApp protocol: QR pairing, E2E encrypted messaging (1-on-1 + group), media, VoIP, connection management.

Ground truth for protocol behavior is WhatsApp Web itself: query the structured [whatspec](https://github.com/oxidezap/whatspec) IR first, restore and inspect the exact locked raw bundle when it cannot answer, and treat **whatsmeow** (Go) and **Baileys** (TypeScript) as second opinions. See `agent_docs/wa_web_reference.md`.

## Crates

- **wacore** — platform-agnostic core: binary protocol, crypto, IQ types, state traits. No Tokio here. Browser WASM has maintained gates; ESP32 remains experimental. See `agent_docs/support.md` for qualified target/runtime/storage profiles.
- **waproto** — statically generated protobuf codecs from `whatsapp.proto`.
- **whatsapp-rust** — Tokio runtime, SQLite persistence (Diesel), high-level API.
- **whatspec-codegen** (`tools/`) — build tooling, never published and outside `default-members`. Regenerates every whatspec-derived file in one pass from a pinned IR commit. Nothing links it.

## Repository tasks

Use `cargo xt --help` for descriptors, MLOW oracles and CI maintenance.
The lightweight dispatcher and CI tasks live in `tools/xtask`; capture-backed
tasks run in release through `tools/oracle-task`. Both stay outside default-members;
`xtask-support` is local and shared with whatspec-codegen. The WhatsApp wasm
host/specs live under `tools/oracle-*`; they use commit-pinned `unwasm-core`
for static analysis and whatspec `wa-store` for capture transport. These tool
members are excluded from `default-members`.
Implement repository-owned executable code, including oracle drivers and task
implementations, in Rust. Do not add Java, C, JavaScript, Python or Bash task
implementations, or embed those implementations in Rust strings. External,
separately pinned reference artifacts may still execute in their original runtime;
keep their proprietary bytes out of Git. Documentation, Cargo/CI configuration,
SQL migrations and protocol schemas retain their native declarative formats.
Do not add runtime dependencies on these tools.

## Build & verify

```bash
cargo fmt --all
cargo nextest run -p <touched crate> --lib              # fast local loop
cargo clippy --workspace --all-targets -- -D warnings   # what CI enforces
```

CI runs tests through [cargo-nextest](https://nexte.st) (`--profile ci`, config in `.config/nextest.toml`); install it from a [pre-built binary](https://nexte.st/docs/installation/pre-built-binaries/) to reproduce a CI failure locally. `cargo test` still works — with one gap in the other direction: nextest cannot run **doctests**, so CI runs `cargo test --doc` as its own step and a doc example you add is only covered there.

Workspace clippy takes minutes — pushing and letting CI parallelize the matrix is usually faster. E2E tests (`cargo nextest run --profile e2e -p e2e-tests`) need the mock server running; see `agent_docs/testing.md`.

Touching `unsafe` — the `Yokeable`/`StableDeref` impls in `wacore-binary`'s `node.rs`, the `set_len` in `zlib_pool.rs` — means CI's Miri gate (`.github/workflows/miri.yml`) is what proves it, since neither clippy nor a native test observes an aliasing violation or an uninit read. Locally: `rustup component add --toolchain nightly-2026-06-16 miri rust-src && cargo +nightly-2026-06-16 miri test -p wacore-binary --lib`. Interpretation is ~100× native, so a fixture that only makes sense at hundreds of KB (zlib window refill, buffer growth) belongs behind `#[cfg_attr(miri, ignore)]` with a small twin that keeps the `unsafe` covered.

## Gotchas

Things that look correct and are not:

- **Device state.** Never mutate `Device` directly, not even in tests — a write-lock mutation bypasses the cached snapshot. Mutate through `DeviceCommand` + `PersistenceManager::process_command()`; read through `get_device_snapshot()`, which returns a cached `Arc<Device>` (sync, refcount-cheap, safe per message) — hold it and borrow fields instead of cloning them. `modify_device_async()` scopes advanced adapters' `&mut Device` trait access while preserving snapshot and save publication, including on cancellation.
- **Locks.** `session_locks` serializes Signal encrypt/decrypt per protocol address; `chat_lanes` (`ChatLane::enqueue_lock` in `src/client.rs`) serializes *incoming* processing per chat. Outgoing sends are deliberately not per-chat locked — WA Web doesn't lock them either.
- **Wire-tagged enums.** Every protocol enum derives `WireEnum`, and its `#[wire = ...]` attribute is the single source of truth for the wire value. Do not also derive `serde::Serialize`/`Deserialize` or add `#[serde(rename_all)]` — the derive owns both. In tagged mode it generates a sibling `<Name>Tag`; parsers must dispatch on `<Name>Tag::try_from(node.tag.as_ref())` rather than string literals, so renaming a tag stays a one-attribute change. Modes and attributes: `agent_docs/architecture.md`.
- **Event payloads are a frozen API.** Sealed with `#[non_exhaustive]` + `#[derive(bon::Builder)]` and constructed via `Type::builder()…build()`; a maybe-absent field is `Option<T>`, never an empty-string or zero sentinel. The full stability policy is the `Event` doc comment in `wacore/src/types/events.rs`.
- **Generated files are generated, not edited.** Regenerate all domains together from the pinned whatspec commit; see `agent_docs/codegen.md`. Inspect the emitter and manifest for current catalog coverage. Unlisted protocol items belong in hand-written siblings.
- **`whatsapp.proto` is not the whole persisted schema.** It comes from whatspec and is regenerated wholesale, so fields we persist but upstream does not declare live in `LOCAL_FIELDS` in `waproto/codegen/retained.rs`, spliced into the descriptor before static generation, and whole retained messages in `LOCAL_BLOCKS` in the codegen's proto emitter. Never hand-edit the `.proto` or `.desc` to add one — the next sync would drop it.
- **Blocking work** — `ureq`, heavy CPU — belongs in `tokio::task::spawn_blocking`; it shares a runtime with the read loop.
- **let-chains**, never nested `if let`. Clippy's `collapsible_if` is denied in CI.
- **No real PII in tests**, including vectors derived from production captures. Regenerate them from fictitious JIDs and numbers.
- **Errors**: `thiserror` for typed errors, `anyhow` where several failure kinds meet. No `.unwrap()` outside tests.

## Adding a feature

Find the wire format before designing anything — see `agent_docs/architecture.md`. IQ requests go through `client.execute(Spec::new(&jid)).await?`, and `IqSpec` constructors take `&Jid` so callers need not clone. Public surface is `pub use` in `src/features/*.rs`, re-exported from `src/features/mod.rs` and `src/lib.rs`.

Comments carry the *why* of a decision, at the single point where it is made. Repeating a rationale at call sites is how it goes stale.

## Working guides

- `agent_docs/architecture.md`: layers, protocol types, ownership and durability.
- `agent_docs/testing.md`: local/CI checks, E2E, layout budgets and captures.
- `agent_docs/support.md`: target, feature, runtime and storage qualification.
- `agent_docs/codegen.md`: generated files, feature graphs and build policy.
- `agent_docs/observability.md`: counters, reports, tracing and measurement scope.
- `agent_docs/wa_web_reference.md`: verify behavior against the pinned source.

Consumer guides and migrations belong in https://github.com/oxidezap/whatsapp-rust-docs.
Update their examples with breaking changes. Keep only permanent contributor
instructions here; PR descriptions and Git history retain task evidence.

## Multi-contributor protocol

Three contributors work on this repository at the same time. GitHub (issues, pull requests, branches, CI) is the shared source of coordination. Every rule above still applies to all of them; this section only adds coordination rules. A personal or harness-level instruction that conflicts with this section yields to it inside this repository.

### Contributors and branches

| Codename | Role | Branch |
|---|---|---|
| ALECTO | Lead developer, works on the local machine. Features and bug fixes, visual parity with WA Electron, live desktop testing, screenshot comparison, motion and interaction, desktop integration, app architecture. Opens pull requests and delegates independent work through issues. | `alecto/<issue-id>-<description>` |
| ATLAS | Repository maintainer and developer. Issues, pull requests, labels, milestones and backlog; code review and merge; CI/CD and regression testing; stability of the integration branch; independent features and fixes; takeover when ALECTO is inactive; coordination of all contributions. | `atlas/<issue-id>-<description>` |
| ORION | Additional developer. Delegated independent tasks: implementation, tests and bug fixes, submitted as pull requests. | `orion/<issue-id>-<description>` |

- The integration branch is `feat-wa-desktop`. Pull requests target it, and ATLAS manages it. `main` is the GitHub default branch and changes only through ATLAS.
- Push only to your own branches. ATLAS and ORION never push to `alecto/` branches. Use a separate branch or git worktree for each parallel piece of work.
- Keep the configured Git author and email. Commit messages stay conventional and carry no model name, AI attribution or codename.
- Never rewrite published history, force push, delete `main` or the integration branch, or weaken branch protection.
- Any contributor may use subagents or other workers, under the same rules.

### Synchronization

- Fetch before starting a task. Check issues, pull requests and remote changes every 10–15 minutes, at a safe point in the work.
- Commit and push every complete unit of work. While actively working, aim for a push every 45 minutes and never go more than 90 minutes without one; if the work is not finished by then, push a real checkpoint to the work branch. Unstable checkpoints never go straight into the integration branch.
- Never create empty commits or fake changes to show activity. During a long investigation or test run with nothing worth committing, record progress on the issue instead.
- Do not hold pushes until a milestone is complete. Push dependencies before delegating work that needs them, and push relevant progress before ending a session when possible.

### Task ownership

Before starting a task:

1. Check the backlog and active issues, and make sure no other contributor has claimed the task.
2. Claim it on the issue with your codename (`owner: <codename>` label) and set its status.
3. Create the work branch, implement, test, and push regularly.
4. Open a pull request when it is ready to integrate.

Status labels: `status: available`, `status: in progress`, `status: in review`, `status: blocked`, `status: takeover`, `status: completed`. Record dependencies, the last checkpoint commit, blockers and test results on the issue. Never work on a task another contributor has claimed without coordinating first.

### Maintainer authority

ATLAS may create and manage issues, set backlog priority, review, request changes, merge pull requests, resolve merge conflicts, manage branches and CI/CD, close issues that are truly done, revert a change that caused a regression, and delete merged work branches that are no longer needed.

ALECTO and ORION submit changes as pull requests; ATLAS does the final review and integration. A routine merge that passes every quality gate needs no approval from the project owner. Major architecture decisions and anything not yet authorized still need the project owner's approval.

### Activity monitoring and failover

- ALECTO's activity is the time of actual pushes to `alecto/` branches as recorded by GitHub, not author or committer timestamps. Pushes to `atlas/`, `orion/` or the integration branch, merges and bot activity never reset the inactivity counter.
- Targets: a push every 45 minutes, at most 90 minutes without one while active, takeover threshold 210 minutes, checks every 15 minutes where the tooling supports it.
- If push times cannot be verified, do not invent activity data and do not treat missing data as inactivity.
- After more than 210 minutes without an ALECTO push, ATLAS may take over unfinished work. First check ALECTO's latest branches, checkpoints and issue status, and confirm there is no recent evidence the task is still active. Record the takeover on the issue (`status: takeover`), branch from the relevant checkpoint into a separate `atlas/` branch, and continue from there without redoing finished work. Never delete or overwrite ALECTO's branches.
- During a takeover ATLAS acts as temporary lead developer as well as maintainer. Work that needs the local desktop or live WA Electron is marked `status: blocked`, and ATLAS moves on to independent work.

### Handback

- When ALECTO returns: fetch everything, review the issues ATLAS took over, sync work and dependencies, and check ownership before resuming any old task. An actual push marks the return.
- Once ATLAS sees a new ALECTO push, it stops taking new tasks that belong to ALECTO, finishes its active task or hands over a safe checkpoint, updates issue ownership, and returns to its supporting role. ATLAS stays repository maintainer throughout.
- A handback must not lose work, create conflicting changes, or introduce regressions.

### Parallel development

Split scope and file ownership before parallel work, avoid concurrent changes to the same module, identify dependencies before delegating, use isolated branches or worktrees, review every contribution before integration, run regression tests after each merge, and size concurrency to the machine's CPU and RAM. Speed never justifies lower quality.

### Product quality

The goal is full visual, functional and UI/UX parity with WA Electron (WhatsApp Web in the Electron wrapper), on native Rust and Iced. Non-negotiable: no visual, UX, functional, security or privacy regression; no unjustified performance loss; no placeholder as a final result; no weakened tests.

WA Electron is the primary reference for visuals and UX. Verify with screenshots, interaction recordings, geometry measurements and direct comparison, and attach comparison evidence to every visual change when possible. Never claim parity from assumptions or unit tests alone. When the reference app is not reachable, mark the visual check as not done. Contributors without a local desktop delegate visual verification to ALECTO.

### Quality gates

Before merging, run the relevant checks:

```bash
cargo test -p wa-desktop
cargo clippy -p wa-desktop --all-targets -- -D warnings
cargo fmt --all -- --check
```

Also run the tests of any other affected crate, and integration, E2E and visual regression tests where relevant. Every contributor's own work gets an independent review before merge. An issue is not done while its acceptance criteria are unmet.

### Security and repository integrity

- Never commit credentials, tokens, authentication sessions or personal data.
- Use test accounts for live WhatsApp testing, and do not access user data the task does not need.
- Never commit `research/` or `.superpowers/`. Visual evidence stays in the research directories.
- No destructive changes, and no breaking architecture decisions that have not been approved.

### Definition of done

A task is done only when the implementation works, its acceptance criteria are met, the relevant tests pass, no regression was found, evidence exists, the pull request has been reviewed and integrated, and the ledger and issue status are updated. The project has not reached full parity while any feature is missing, a visual difference is unresolved, or an important test has not been run.
