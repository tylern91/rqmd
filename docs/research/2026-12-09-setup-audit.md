# Setup audit: CI, release, test and tooling hygiene (2026-12-09)

## Scope and method

This audit covers the repository's setup, not its retrieval features: CI and release workflows, Cargo and lint configuration, `unsafe` and environment handling, the acceptance test tier and its gates, contributor and user docs, the MCP daemon and HTTP server, and the helper scripts.

It follows the docs/audit method from rust-anything:

- **8 disjoint lanes** (a to h), each with its own file set so that no two auditors read the same code: (a) CI workflows, (b) Cargo and lint config, (c) `unsafe` and env-var safety, (d) acceptance and integration tests, (e) release and publish workflows, (f) docs claims, (g) MCP daemon and server, (h) scripts and repo tooling.
- Each lane marked its findings **CONFIRMED** (reproduced from code or a command), **PLAUSIBLE** (supported by the code but not reproduced) or **WEAK**. No lane reported a WEAK finding.
- Every finding went to **two independent verifiers**. Each one gave a verdict (holds, partial or refuted), a severity and an action. A finding **survives unless it is refuted**. When the two verifiers disagreed on the action, this report uses the more conservative one.

## Summary

| Lane | Area | Found | Verified (survived) | Refuted |
|---|---|---|---|---|
| a | CI workflows | 18 | 16 | 2 (a-5, a-17) |
| b | Cargo and lint config | 5 | 5 | 0 |
| c | `unsafe` and env safety | 7 | 7 | 0 |
| d | Acceptance and integration tests | 12 | 12 | 0 |
| e | Release and publish | 10 | 9 | 1 (e-1) |
| f | Docs claims | 6 | 6 | 0 |
| g | MCP daemon and server | 11 | 11 | 0 |
| h | Scripts and tooling | 13 | 12 | 1 (h-2) |
| **Total** | | **82** | **78** | **4** |

Of the 78 survivors, 50 need action (35 small fixes, 15 in PRs or design issues) and 28 are accepted with no change. Most survivors were narrowed to `partial` during verification. No finding was rated above medium.

## Findings that need action

Themes are ordered by their highest severity.

### 1. MCP daemon pidfile and log handling (medium)

- **g-1** `crates/rqmd-cli/src/commands/mcp.rs:156-157`, `crates/rqmd-cli/src/daemon.rs:91`: the daemon log (`File::create`) and the pidfile (`fs::write`) follow symlinks, and `.rqmd/` can come from a cloned repo.
- **g-3** `crates/rqmd-cli/src/commands/mcp.rs:60-75`: foreground `--http` ignores an existing pidfile, overwrites it on bind, and removes it unconditionally on exit, including after a failed bind.
- **g-2** `crates/rqmd-cli/src/daemon.rs:133-148`: `verify_identity` never compares `health.index_dir` with the recorded index dir, although the comment at `crates/rqmd-mcp/src/lib.rs:223-224` says it does.

### 2. Release pipeline recovery and hardening (medium)

- **e-3** `.github/workflows/release.yml:127-135,274-300`: the tag push and `gh release create` are separate steps. A re-run after a failure between them sees the tag, skips everything and ends green with no Release, and the `publish-assets` recovery then fails at `gh release upload`.
- **a-12** `.github/workflows/msrv-track.yml:107-110`: `actions/create-github-app-token@v3`, the step that receives the App private key, uses a mutable tag, while the step above it is SHA-pinned.
- **e-2** `.github/workflows/release.yml:33-41`: `workflow_dispatch` has no `refs/heads/main` check.
- **e-5** `.github/workflows/release.yml:254-259`: the GPG test sign uses the default key and never `GPG_KEY_ID`, so a wrong key ID passes the check and fails later at `git tag -s`.
- **e-12** `.github/workflows/publish-assets.yml:163-167`: `finalize-notes` checks out without `ref: inputs.tag`, so a dispatch recovery reads a later CHANGELOG.

### 3. Acceptance test isolation from the environment (medium)

- **d-3** `crates/rqmd-cli/tests/acceptance/helpers.rs:17-21`: an ambient `RQMD_INDEX_DIR` overrides the cwd `.rqmd/` in every `rqmd_in_cwd` test.
- **d-4** `crates/rqmd-cli/tests/acceptance/helpers.rs:8-12`: `rqmd()` clears no env, so `RQMD_NO_EXPAND`, `RQMD_QUERY_CACHE`, `RQMD_ORT_EP` and `RUST_LOG` reach most tests.

### 4. Acceptance lint and ac-gate matching (medium)

- **d-8 / h-8** `scripts/lint-acceptance-tests.sh:44-58`: a second attribute line after `#[test]` (for example `#[cfg(unix)]`) resets `attr_pending`, so the fn name is never checked (`security.rs:65-67`, `:208-210`). The ac-gate still catches an ignored test or a non-`ac_N_` name downstream.
- **a-3** `.github/workflows/rust.yml:337,358,398`: the gate matches only column-0 `fn ac_`, while the lint accepts `pub`, `async` and indented forms.

### 5. MCP server error reporting (low)

- **g-6** `crates/rqmd-mcp/src/server.rs:317` with `crates/rqmd-core/src/db.rs:68-71`: store-open errors pass absolute db and WAL paths to MCP clients, against the "replies never disclose filesystem paths" promise at `server.rs:342-344`.
- **g-8** `crates/rqmd-mcp/src/server.rs:990-1025`: `build_status` maps every query failure to 0 or an empty list, so a broken index reports as empty and healthy.
- **g-7** `crates/rqmd-mcp/src/server.rs:790-792,910-912`: in `get` and `multi_get`, a DB error or a missing content row becomes an empty body under a valid header.

### 6. `unsafe` documentation (low)

- **c-4** `Cargo.toml:9-10`: `clippy::undocumented_unsafe_blocks` is off, and about 11 unsafe sites in 4 files have no SAFETY comment (for example `daemon.rs:420`, `format.rs:149`, `commands/mcp.rs:200`).
- **c-1** `crates/rqmd-core/src/fts.rs:1038-1044`: the SAFETY comment's two facts are false: `lock_wait_budget` reads the variable on every call, and CI runs the threaded harness.
- **c-8** `crates/rqmd-cli/src/commands/mcp.rs:200-205`: the `setsid()` return value is ignored and has no SAFETY comment. The failure path cannot be reached in practice.

### 7. Docs that disagree with code (low to medium)

- **f-4** `CONTRIBUTING.md:85-91`: "the exact commands CI runs" lists `cargo test --workspace --lib`, but CI runs all targets with `--locked`.
- **f-1** `README.md:70`: says Rust >=1.78, but the MSRV is 1.99 (`Cargo.toml:7`, `docs/INSTALL.md:18`).
- **f-2** `docs/MODELS.md:82`: says `HF_HUB_CACHE` is not read, but hf-hub reads it first.
- **f-3** `BENCHMARK.md:121`: the title and path BM25 boosts are swapped compared with `fts.rs:287-288`. The line sits in a historical spike section and needs a note.
- **f-5** `CHANGELOG.md:6`: names `rqmd query --json`, which does not exist (the flag is `--format`).
- **f-6** `SECURITY.md:21-24`: describes only the Trivy gate and leaves out the cargo-audit job that blocks HIGH advisories.
- **e-9** `packaging/homebrew/rqmd.rb.template:14`: says "single static binary", but the Linux asset is gnu and dynamically linked against glibc (README repeats it).
- **g-10** `docs/MCP.md:19-20`: does not mention the startup model prefetch or point to `RQMD_NO_MODEL_PREFETCH` in `docs/CONFIGURATION.md:186`.
- **b-4** `.cargo/config.toml:12-15`: the `[env]` comment says "test processes", but the setting also reaches `cargo run`.

### 8. Stale or fragile scripts (low to medium)

- **h-4** `scripts/pre-push:16-22`: greps crate `version =` lines that are `version.workspace = true`, so under `pipefail` it exits 1 with no message (not installed by default).
- **h-3** `scripts/pre-push:3`: names a `skills/` installer that does not exist.
- **h-6** `scripts/clean-target.sh:55-64`: the depth-1 sweep can `rm -rf` a whole profile dir, and `find` errors are hidden, so a non-numeric `--days` reports "nothing older than".
- **h-1** `scripts/crosscheck.sh:24-27`: the path constants predate `crates/` and point at directories that do not exist.
- **h-10** `scripts/update-homebrew-formula.sh:49-64`: a 200 response with a bad body renders a sha256 with no `[0-9a-f]{64}` check.
- **h-12** `scripts/install.sh:25-28`: a relative `target/<profile>` breaks with `CARGO_TARGET_DIR`, and the "temp file then rename" comment is wrong.
- **h-13** `scripts/install-git-hooks.sh:17-24`: fails in a linked worktree, where `.git` is a file.
- **h-5** `CLAUDE.md:1-28`: inlines the RTK block that it also imports through `AGENTS.md` and `RTK.md`, so the text loads twice and the copies have drifted.

### 9. Design-level items (issues)

- **a-4** `.github/workflows/rust.yml:378-403`: the revert ledger checks only that a (suite, ac) row exists, never `verified_sha`, so editing an already-ledgered test passes.
- **a-9** `.github/workflows/rust.yml:138-140`: clippy and rustfmt run only on macOS, so the Linux-only cfg code (`exit.rs:99`) is never linted.
- **d-1** `crates/rqmd-cli/tests/acceptance/output_plain.rs:141-161`: without a pty, the test returns early and the ledger records `passed`.
- **d-9** `scripts/lint-acceptance-tests.sh:61-89`: Rule B lints only `.assert()`, and any `.stdout(` in the window counts.
- **d-11** `crates/rqmd-llm/tests/engine_bump_gate.rs:243-318`: the engine-bump gate is a manual `#[ignore]` pair, and the compare step does not check `force_cpu` or a changed label.
- **b-5** `Cargo.toml:9-10`: no `[workspace.lints.rust]` table, so `unsafe_code` is not gated.
- **a-11 / e-8** `.github/workflows/rust.yml:127,196`, `release.yml:64,74,330`, `publish-assets.yml:99,108`: third-party actions float on tags or `@master`, while `security.yml:49` is SHA-pinned.
- **b-2** `.cargo/audit.toml:9-41`: no yanked policy, and lock-soak checks only crates a PR adds or changes.
- **e-11** `.github/workflows/publish-assets.yml:98-99,118`: the dist build uses floating stable, so a rebuild of the same tag is not reproducible.
- **e-4** `.github/workflows/release.yml:177-187`: notes shorter than 10 characters skip tag and release with only a notice.
- **g-5** `crates/rqmd-mcp/src/lib.rs:390-394`: with `--host 0.0.0.0`, the Host allowlist rejects remote clients that send the machine's real name, and `docs/MCP.md` does not say so.
- **g-9** `crates/rqmd-mcp/src/lib.rs:302-326,452`: no timeout or concurrency layer on the HTTP router.

## Accepted, no action

These hold at least in part, but the behaviour is intentional and documented, or it is already caught somewhere else:

- **CI gate behaviour by design:** a-1, a-2 (ac-gate fails hard elsewhere); a-6 (skipped counts as success); a-7, b-1 (MSRV leg is advisory); a-8 (index_rebuild runs in ac-gate); a-10 (dist build only after merge); a-13, a-14 (lock-soak and its waiver label are advisory, and no checks are required); a-15 (msrv-track runs only from main, on purpose); a-18 (Trivy HIGH is not blocking, and cargo-audit is the HIGH gate); a-19, b-3 (tokenizers and ort move only by hand).
- **Env and `unsafe` safety:** c-2, c-3 (std's env lock serializes the reads); c-5 (EPERM recycling window in `wait_for_gone`; one verifier refuted it, but `while pid_alive(pid)` is a cheap follow-up); c-7 (hook keeps the foreground group on a tty, on purpose).
- **Tests and gates:** d-2 (root-only early return, documented); d-5, d-6 (unproven, or covered by vsearch; d-4's helper scrub covers RUST_LOG); d-7 (claim overstated); d-10, h-9 (ac-gate Checks 1 to 3 catch these); d-12 (generous wall-clock bounds); h-7 (no `.rs` files in subdirectories today).
- **Release and server:** e-13 (`.sha256` sidecars still uploaded); g-4 (`docs/MCP.md` already warns that a non-loopback listener has no auth); g-11 (guarded by the start-time check, and Foreign never signals); h-11 (ephemeral runner, short-lived token, EXIT trap).

Refuted, and dropped: a-5, a-17, e-1, h-2.

## Disposition

Each fix group from the synthesis, with where it ended up. "Refuted" findings (a-5, a-17 and any others listed in the summary table) need no action. The `accepted` group holds findings that were judged correct as written or not worth a change; their ids are listed in the last row.

| Group | Findings | Outcome |
|---|---|---|
| docs-accuracy | f-1 to f-6, e-9, g-10, b-4 | Fixed in #321 |
| scripts-tooling | h-1, h-3, h-4, h-10, h-12, h-13 | Fixed in #325 (the git-lfs part of h-13 is left as is, because the generated hook mirrors the git-lfs shim) |
| agent-instruction duplication | h-5 | Not changed: `CLAUDE.md`, `AGENTS.md` and `RTK.md` carry ownership markers from `rtk init`, and editing instruction files is the maintainer's call |
| acceptance-env-scrub | d-3, d-4 | Fixed in #325 |
| acceptance-lint-regex | d-8, h-8, a-3 | d-8 and h-8 fixed in #325; a-3 edits `.github/workflows/rust.yml`, which the fix lanes may not touch, so it is open and belongs with #316 |
| clean-target | h-6 | Fixed in #325 |
| mcp-daemon-pidfile | g-1, g-2, g-3 | Fixed in #324 |
| unsafe-docs | c-1 to c-5, c-8 | Fixed in #324 (the test-only `set_var` races are documented, not serialized: rqmd-core and rqmd-mcp have no `serial_test` dev-dependency) |
| mcp-server-errors | g-6, g-7, g-8 | Fixed in #326 |
| ci-gate-design | a-4, a-9, b-5, d-1, d-9, d-11 | Issue #316 |
| supply-chain-pinning | a-11, b-2, e-4, e-8, e-11 | Issue #317 |
| mcp-http-exposure | g-5, g-9 | Issue #318 |
| release-rerun-recovery, release-workflow-small | e-3, a-12, e-2, e-5, e-12 | Issue #319 (release workflow edits wait until after the v0.35.0 release) |
| accepted | a-1, a-2, a-6, a-7, a-8, a-10, a-13, a-14, a-15, a-18, a-19, b-1, b-3, c-2, c-3, c-5, c-7, d-2, d-5, d-6, d-7, d-10, d-12, e-13, g-4, g-11, h-7, h-9, h-11 | No change |

Two follow-ups that came out of the fixes themselves are not findings: the MCP `check_collections` error still forwards its message (it lists registered collection names and no paths), and the new foreground-daemon refusal wiring in `commands/mcp.rs` has no test that fails when reverted (its decision function does).
