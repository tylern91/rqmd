# rqmd Changelog

## [Unreleased]

## [0.36.0] - 2026-12-18

### Changed
- The reranker now scores each pair inside the rerank template that ships in the Qwen3-Reranker GGUF (`tokenizer.chat_template.rerank`) instead of a bare `Query: …\nDocument: …` string, as upstream qmd does. Without the template the reranker is never asked the yes/no question its scoring head was trained on; the template adds about 70 tokens per pair. `rerank_score` values shift upward, so result order and blended `score` change; cached rerank scores from older versions are not reused. A rerank model without the template keeps the old prompt.
- CI gate coverage: the ac-gate revert-evidence check now accepts a ledger row only when its `verified_sha` is a commit of the PR at which the changed test's body matches HEAD (`scripts/check-revert-evidence.sh`); `clippy` and `rustfmt` also run on every Linux leg, including the MSRV toolchain; `output_plain` `ac_2` and `ac_3` are reported as skipped (and fail the gate) instead of passed when no pseudo-terminal is available; the acceptance lint rejects `#[ignore]` tests and `.output()` tests that assert nothing; the llama.cpp bump gate's compare step refuses a run labelled like the reference or with a different `RQMD_FORCE_CPU` (running it stays manual); the workspace sets `unsafe_code = "deny"`, with a `#[allow(unsafe_code)]` on each function that needs unsafe. #316.
- `serde`, `serde_core` and `serde_derive` are now 1.0.228 (was 1.0.229, which crates.io yanked on 2026-12-08), so `cargo install --locked` no longer warns about them. 1.0.228 was published 2025-09-27, past the 30-day soak. `serde_json` stays 1.0.157. Only `Cargo.lock` changes. `pin-project-lite` 0.2.17 is also yanked and stays until 0.2.19 soaks on 2027-01-01; `.cargo/audit.toml` records it. Part of #330.

### Added
- A container image for the HTTP MCP server: `docker build .` at the repo root builds it (the release `--profile dist` build on Debian trixie, non-root UID 10001, `/data/index` and `/data/models` volumes, a `/health` healthcheck), and `publish-assets.yml` pushes `ghcr.io/tylern91/rqmd` for each release tag as one amd64 and arm64 manifest, signed with cosign (keyless) and with a build-provenance attestation. A manual dispatch with a tag that is not an existing `vX.Y.Z` fails before any build or push. `docs/INSTALL.md` and `docs/MCP.md` cover the mounts, loopback-only publishing and one-shot `update`/`embed`. (#323)
- `rqmd vectors export <file> [-c collection]` and `rqmd vectors import <file>` move embeddings between indexes that hold the same documents, so a second machine no longer embeds them again. The bundle is a SQLite file keyed by content hash that holds no path, collection name or vid. Import loads no model, takes the index lock, checks the whole bundle (format version, dimension, backend, model, context size, fingerprint, reuse keys, and the chunks the local text produces) before writing the first vector, and skips documents that are not indexed or are already embedded here. (#322)

### Security
- Every GitHub Actions `uses:` ref in `.github/workflows/` is now a full commit SHA with its release in a trailing comment, Dependabot's `github-actions` ecosystem bumps them, and the policy is in CONTRIBUTING.md. `release.yml` passes `publish-assets.yml` an explicit `HOMEBREW_APP_PRIVATE_KEY` instead of `secrets: inherit`, and `publish-assets.yml` builds the release binaries with Rust 1.100.1 instead of floating `stable`. CONTRIBUTING.md also states that a yanked crate already in `Cargo.lock` needs a `yanked-locked:` line in `.cargo/audit.toml` (a manual check). (#317)
- The HTTP MCP server now bounds what one peer can hold open, on every bind: at most 512 connections, 64 `/mcp` requests in progress (a request over the cap gets `503`), 10 s to send request headers and 30 s between request body chunks. `/health` stays outside the request cap, so a flood of tool calls or a slow client cannot stall `rqmd mcp status`. `docs/MCP.md` now also states what the Host allowlist accepts for a non-loopback bind and that the server has no authentication (#318).

### Fixed
- An empty release-notes body now fails the `release` job instead of skipping the tag and Release and ending green. (#317)
- The release workflow no longer ends green with no Release after a run dies between pushing the tag and creating the Release: a re-run finds the version tag on the commit, creates the Release from the tag's notes under the same version, and starts the asset publish (`scripts/release-state.sh`). A manual run from a branch other than `main` is refused, a merged-PR run checks out the merge commit instead of the PR merge ref, and the GPG test-sign step now signs with `GPG_KEY_ID` so its key-id error is real. The `publish-assets.yml` notes refresh checks out the tagged commit, so its notes come from that commit's `CHANGELOG.md`. (#319)
- The MCP `query` tool no longer holds a call past its deadline while the startup model download is still running: after `RQMD_MCP_TOOL_TIMEOUT_SECS` (default 120) it returns the tool error `models are still downloading; retry shortly` and leaves the download running, so a later call works. The HTTP session idle limit is now twice that timeout plus 60 s (at least 300 s), so a long tool call is not cut at 300 s. (#331)
- The release changelog stamper (`scripts/stamp-changelog-refs.sh`) no longer lists every commit of a large release on each bullet it cannot match to one commit. A release of more than `STAMP_MAX_FALLBACK_REFS` commits (default 5) now gets one compare link for the range on such a bullet. Listing them all made the v0.35.0 release body 184,988 characters, over GitHub's 125,000-character limit, so the Release was not created after the tag was pushed. A bullet that matches one commit scope still links that commit.

## [0.35.0] - 2026-12-10

### Added
- `rqmd query --format json` and the MCP `query` tool now return the raw reranker score of each hit as
  `rerank_score`, beside the blended `score`. It is `null` in JSON (and left out of the MCP text)
  when reranking was skipped or failed, and for `search` and `vsearch`. Result order and the
  blended `score` are unchanged.
- A keyword query for a number written with thousands separators, such as `1,031,369`, now also
  matches the same number written as `1031369`. Terms with a decimal part, groups that are not
  three digits (`1,23,456`) and other comma uses (`a,b`) are searched as before. The reverse, a
  query for `1031369` finding a document that writes `1,031,369`, still does not match.
- YAML (`.yaml`, `.yml`), JSON (`.json`), Bash (`.sh`, `.bash`) and TOML (`.toml`) files are now
  chunked at structural boundaries instead of as plain text, so `rqmd status` no longer lists them
  after `Without:`. YAML and JSON chunk at top-level keys (YAML also at top-level list items), Bash
  at function definitions, and TOML at tables and arrays of tables; a nested key, function or table
  is not a boundary. Comments above a Bash function or the first TOML table stay with it. Each
  language carries its own fingerprint marker, so only these files are re-embedded once, and a chunk
  whose text is unchanged (every file of up to 3,600 bytes) reuses its stored vector. See
  [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#ast-chunking-source-code).
- `rqmd update --exclude <name>` (repeatable, not combinable with `-c`) updates every collection except
  the named ones. An excluded collection is neither re-indexed nor pruned, a name that matches no
  collection is an error, and the run leaves a pending full-text rebuild pending, as `-c` does.
- The interrupt message of `rqmd embed`, `update` and `watch` now names the process that sent the
  signal: `rqmd: interrupted by SIGTERM from pid 4242 (zsh)`. A stray `kill` or `pkill` that stops
  a long run can now be traced. The name is read while the sender is still alive
  (`/proc/<pid>/comm` on Linux, `proc_name` on macOS); a sender that has already exited is shown by
  pid alone. A signal the kernel raises itself, such as Ctrl-C at a Linux terminal, prints the
  message as before, and so does Ctrl-C at a macOS terminal (see Fixed). The exit code, the resume
  hint and the second-signal behaviour are unchanged.
- The MCP server now downloads any missing models in the background when it starts, so the first
  `query` on a fresh machine no longer spends its deadline on the download. Only the `llama`
  backend downloads; nothing is loaded into memory. It is skipped when `HF_HUB_OFFLINE` is set,
  when all models are cached, or with `RQMD_NO_MODEL_PREFETCH=1`. A failed download is logged to
  stderr and the first `query` retries it.

### Changed
- Chunking a large document is no longer quadratic in its size: code fences and break points are
  now found by binary search instead of a scan per match and per window, so a document with
  thousands of headings and fences chunks in linear time. Chunk boundaries and text are
  byte-identical, so the embed fingerprint is unchanged and no index is re-embedded.
- `llama-cpp-2` and `llama-cpp-sys-2` `0.1.154` -> `0.1.160` (published 2026-10-15, past the 30-day
  soak), through the llama.cpp bump gate: the cosine of all 14 sample vectors against the old
  engine is 1.000000 on Metal and on the CPU (`RQMD_FORCE_CPU=1`), so stored vectors stay valid,
  nothing needs `rqmd embed --rebuild` and the embed fingerprint is unchanged. The new crate
  moves tokenizing and detokenizing to `LlamaModel::vocab()`; rqmd-llm follows. One difference:
  a text with an interior NUL byte is now tokenized instead of rejected. Closes #250.
- Keyword search behaviour for hyphenated terms is now pinned by tests: `foo-bar` is matched as the
  adjacent phrase `foo bar` (so `foo` and `bar` alone also find the document), a leading `-foo`
  excludes `foo` and is reported as a parse warning, and a spaced `foo - bar` excludes `bar`. No
  search behaviour changes. An end-to-end test indexes a document with `foo-bar` and checks that
  `rqmd search foo-bar` and `rqmd search foo` both find it.

### Changed
- Model downloads now use hf-hub 1.0 and reqwest 0.13, moved together because
  hf-hub 1.0 needs reqwest 0.13. The Hugging Face cache layout on disk is
  unchanged (`models--<owner>--<name>/{refs,snapshots,blobs}`), so models
  you have already downloaded are found without a new download, and
  `HF_HUB_OFFLINE`, `HF_ENDPOINT`, `HF_HOME` and the token lookup behave as
  before. Build requirement: reqwest 0.13 uses rustls with `aws-lc-sys`, which
  is compiled from source with the C compiler you already need for llama.cpp
  (cmake is used only where aws-lc has no pre-generated bindings; no NASM or
  Go on macOS arm64 or Linux x86_64). The third-party license file now also
  lists ISC and BSD-2-Clause crates.
- A `-c` or `collections` name that is not registered is now an error that names it and lists the registered collections, instead of "No results". `rqmd query`, `search` and `vsearch` and the MCP `query`, `search` and `multi_get` tools check it before any refresh or model load; a registered collection with no matching documents still answers "No results".

### Fixed
- The MCP `status` tool and the `get` and `multi_get` tools no longer report healthy-looking empty results when the index cannot be read: a failing query in `status` is now a tool error instead of a count of 0 or "No collections", `get` fails instead of returning an empty body under the document header, and `multi_get` prints an error line for a document it cannot read while still returning the others. Output for a readable index is unchanged.
- MCP error replies for a failed store open, index reload, inference backend load, search or query, and for a failed document read, now name only the kind of failure and no longer include filesystem paths; the full error is written to the server's stderr.
- The MCP daemon no longer follows a symlink at `.rqmd/mcp.pid` or `.rqmd/mcp.log` (a cloned
  repository can ship a `.rqmd/` with planted links), and it now checks that the daemon behind a
  pidfile serves the index being operated on before `mcp stop` or `mcp status` act on it. A
  foreground `rqmd mcp --http` refuses to start over a pidfile whose daemon may still be alive, and
  removes the pidfile only if it wrote it. A pid that answers EPERM counts as alive while waiting for
  a stop, and a failed `setsid` aborts the spawn instead of leaving a daemon on the terminal's session.
- Workspace lint `clippy::undocumented_unsafe_blocks` is now denied, and every `unsafe` block carries
  a `SAFETY:` comment.
- The MCP `query` tool no longer starts a second download of the models while the startup download is still running: the first `query` now waits for it, and downloads on its own only when the startup download failed. Setting `RQMD_NO_MODEL_PREFETCH=1` still skips the startup download. Closes #305.
- Ctrl-C at a macOS terminal now prints `rqmd: interrupted by SIGINT` without naming the terminal
  emulator. macOS reports the process that wrote the key to the terminal as the sender; that
  process owns the pty and has no controlling terminal itself, so a SIGINT whose sender has none
  while rqmd has one is treated as the terminal's own. A `kill -INT` from a shell still names its
  sender, as does every other signal. Limit: a `kill -INT` from a process with no controlling
  terminal (a launchd job, for example) is not named either, because it looks the same as Ctrl-C.
- `rqmd collection add` now warns on stderr when the new root lies inside, contains or equals the
  root of another collection, names that collection and suggests `--ignore` for the inner subtree.
  The collection is still added and the exit code stays 0. Re-adding a name never warns against
  itself. `rqmd query` also shows one file once when two collection roots nest: hits that share a
  content hash and resolve to the same absolute path collapse to the best-ranked one, while
  different files with identical content stay separate.
- An interrupted `rqmd embed` no longer leaks a multi-hundred-megabyte `.hnsw.usearch.tmp-<pid>` file
  in the index directory. The checkpoint writer now deletes its temp file on any failed save, fsync
  or rename, and every writer (`embed`, `update`, `watch`, `collection`) sweeps temp files that a
  killed or crashed run left behind as soon as it takes the write lock. Only regular files directly
  in the index directory that match `.hnsw.usearch.tmp-<digits>` are removed, never one owned by the
  running process, and `tantivy/`, the SQLite files and symlinks are untouched. One hundred such
  orphans had grown to 44 GB. `rqmd doctor` now reports the orphan count and size.

### Changed
- The full-text index now uses tantivy 0.27.0 (was 0.26.1). The analyzer tokens are unchanged
  (the golden-corpus test passes as captured on 0.26.1) and the index format version stays 7, so an
  existing index opens as before and is not rebuilt. The bump moves zstd to 0.14 and lru to 0.18,
  which carry the fixes for the zstd-safe advisories, so the ignore entries for RUSTSEC-2026-0391,
  0395 to 0406 and 0410 are gone from `.cargo/audit.toml`.
- The MCP server now uses rmcp 3.9.0 (was 3.6.0). rqmd-mcp's rmcp feature list is unchanged (`server`,
  `macros`, `schemars`, `transport-io`, `transport-streamable-http-server`), so no OAuth or HTTP
  client code is compiled in, and no change to the MCP tools or transports is needed. The patched
  release carries the fixes for RUSTSEC-2026-0457 and RUSTSEC-2026-0462, so both ignore entries are
  gone from `.cargo/audit.toml`.
- SQLite is now rusqlite 0.41.0 with libsqlite3-sys 0.39.1, which bundles SQLite 3.54.1 (was
  rusqlite 0.40.2 and SQLite 3.53.2). This carries the fix for RUSTSEC-2026-0459, so its ignore
  entry is gone from `.cargo/audit.toml` and `cargo audit` still exits 0. The `-wal` page-size
  check in `open_db` stays as defence in depth. Search output on a copy of a real index is
  byte-identical to rqmd 0.34.0, and the index format is unchanged.

### Security
- `serde_json` `1.0.154` -> `1.0.157`, fixing RUSTSEC-2026-0650 (a nested `RawValue` payload overflows
  the stack past the 128-level depth limit) and RUSTSEC-2026-0649 (`RawValue` deserialized from a
  `Map` skips JSON validation). 0650 is reachable: rmcp parses each MCP request body, over HTTP and
  over stdio, into JSON values, and axum turns on `serde_json`'s `raw_value` feature; it is a denial
  of service, and the HTTP server listens on loopback unless a non-loopback host is opted in. 0649
  has no call site in rqmd. `1.0.157` was published 2026-12-07, so this bump is a one-off waiver of
  the 30-day soak, carried by the `soak-waiver` PR label; the DoS class alone would not qualify.
  Closes #311 and #312.
- `.cargo/audit.toml` now ignores RUSTSEC-2026-0592 (`url` 2.5.8, stack overflow in
  `Url::origin()` on nested `blob:` URLs), RUSTSEC-2026-0543 (`chrono`) and RUSTSEC-2026-0542
  (`humantime`), the last two being unmaintained notices. `Url::origin()` is not reachable:
  no rqmd crate calls it, and the only call in the dependency tree sits behind rmcp's
  `__reqwest` feature, which rqmd-mcp does not enable. The patched `url` 2.5.9 was published
  2026-11-20, so the bump waits for the 30-day soak and the ignore comes out with it on or after
  2026-12-20. `chrono` and `humantime` reach rqmd only through rmcp, schemars and the hf-hub
  download crates.
- rustix is now 1.1.6 (was 1.1.4), which carries the fix for RUSTSEC-2026-0486. rustix reaches
  rqmd through `fs4` (the tantivy index lock) and `tempfile`. Only `Cargo.lock` changes;
  `cargo tree -i rustix` shows the single version 1.1.6.
- rqmd now refuses to open an index whose `-wal` file declares a different page size than the
  database (RUSTSEC-2026-0459, SQLite before 3.54.0 can return uninitialized memory for such a
  pair). A cloned repo can ship a crafted `.rqmd/index.sqlite` and `-wal`, and any command run
  inside it opens that index, so the check runs in `open_db` and in the read-only open of
  `rqmd watch`, before SQLite sees the files. A symlinked `index.sqlite` is followed to its
  target, where SQLite looks for the log. An honest index always agrees with its log, so nothing
  changes for one. The error names the two page sizes and the `-wal` file to delete if the
  database is trusted. This closes the one advisory's trigger only: other crafted indexes still
  open. The rusqlite 0.41 bump in this release bundles SQLite 3.54.1, which carries the fix for
  RUSTSEC-2026-0459 itself, and the check stays as defence in depth.

### Changed
- **Breaking for a project-local index over notes outside the project.** `rqmd update`, `rqmd watch`
  and the MCP `refresh: true` pass now skip a collection of a project-local `.rqmd/` index whose
  directory resolves outside the project directory (#227, stage 2 of the design in #148; stage 1
  only warned in 0.34.0). The skipped collection is named once per process on stderr
  (`WARN: skipping collection '<name>' (<path>): outside the project directory; pass
  --allow-external-paths to index it`), nothing is read from it and nothing is pruned, so its
  existing documents stay searchable. The run goes on with the other collections and exits as it
  does for a missing directory (status 0). Pass `--allow-external-paths` to `rqmd update`,
  `rqmd watch` or `rqmd mcp` to index it for that invocation; `--allow-refresh` does not imply it,
  and a `--daemon` keeps the decision of the command that started it. An explicit `--index-dir` and
  the global index are unchanged. `rqmd collection list` and `collection show` mark such a
  collection `(outside project; skipped)`, `rqmd doctor` marks it and warns, and `rqmd status`
  prints a count. To keep an intentional outside collection, run `rqmd update --allow-external-paths`
  or move it to `--index-dir` or the global index; see
  [Migrating](docs/MIGRATING.md) and [SECURITY.md](SECURITY.md#collections-outside-the-project).

## [0.34.0] - 2026-11-08

### Added
- A measurement for #126, whether merging a very short chunk into its neighbour is worth doing:
  an `#[ignore]` test in `crates/rqmd-core/tests/chunk_merge_measurement.rs` that a maintainer
  runs by hand with `RQMD_MEASURE_INDEX` set to an `index.sqlite`. It opens the index read-only,
  runs the real splitter on every distinct active document and reports, overall and per
  collection, how many chunks fall below 200, 400 and 800 characters, how many documents and
  chunks a merge would change, and the size of the merged chunks against the chunk size and an
  estimated token limit. CI runs only its model-free merge-simulation tests. No runtime
  behaviour, fingerprint, chunking or index format changes, and no re-embed is needed.
- `rqmd update`, `rqmd watch` and the MCP `refresh: true` pass now warn on stderr when a collection
  of a project-local `.rqmd/` index resolves outside the project directory (#227, stage 1 of the
  design in #148). The collection is still indexed; the warning says a future release will skip it.
  A relative stored path is read against the project directory, a symlinked root is judged by its
  target, a path that does not exist keeps only its `directory not found` warning, and control
  characters in the printed name and path are replaced. `watch` and the MCP server warn once per
  collection per process. An explicit `--index-dir` and the global index print nothing new. See
  [SECURITY.md](SECURITY.md#collections-outside-the-project).
- `rqmd query --cache` (or `RQMD_QUERY_CACHE=1`) reuses query-expansion output and rerank scores
  from earlier queries, so a repeated query calls neither the generation model nor the reranker
  and returns the same results. Off by default: without it `query` creates no file and its output
  is unchanged. The cache is a separate `model_cache.sqlite` beside the index (mode `0600` on
  Unix); `index.sqlite`, the embed fingerprint, chunking and the index format are untouched, and
  no re-embed is needed. Keys cover the query, intent, chunk text, model name with its weights
  file's size and modification time, and prompt version, so an edited note or a replaced model
  misses. Only real model output is stored, never a failed, skipped or timed-out rerank or
  expansion. It holds at most 10,000 rows, evicting the least recently used;
  `rqmd embed --clear-cache` deletes it, `rqmd status` shows its row count when it exists, and
  `--no-cache` turns it off for one run. The file keeps query-derived text and scores on disk. See
  [docs/CLI.md](docs/CLI.md#query-cache).
- `rqmd collection set <name>` keeps documents out of `rqmd embed` while they stay searchable by
  keyword (#147). `--embed-ignore PATTERN` (repeatable, the `--ignore` glob syntax, matched on the
  collection-relative path) and `--embed-max-bytes BYTES` (measured on the indexed text, not the
  raw file) are stored with the collection, kept by a re-add, shown by `collection show`, and
  removed with `--clear-embed-ignore` / `--clear-embed-max-bytes`. Excluded documents are not
  pending, so `rqmd embed` still takes its "all content hashes already have embeddings" path, and
  `rqmd status` and `rqmd doctor` report how many are excluded and why. Vectors that already exist
  for a newly excluded document are kept by a plain `rqmd embed` and dropped by
  `rqmd embed --cleanup`; vector search (`vsearch`, `query`, `similar`) never returns an excluded
  document, including through a vector shared with identical text in another collection. Two
  nullable columns are added to `store_collections` on open. The rules are not part of the embed
  fingerprint: with none configured, the embedded set and every command's output are unchanged
  and nothing is re-embedded. See
  [docs/CONFIGURATION.md](docs/CONFIGURATION.md#excluding-documents-from-embedding).
- A gate for `llama-cpp-2` (llama.cpp) bumps, documented in
  [CONTRIBUTING.md](CONTRIBUTING.md#llamacpp-llama-cpp-2-bump-gate) and tracked in #151. The embed
  fingerprint does not name the inference engine, so a bump could change stored-vector values
  while chunk reuse keeps mixing old-engine and new-engine vectors. The gate embeds a fixed sample
  (short, near the 2044-token limit, CJK, code) with the old and the new engine and requires a
  cosine similarity of at least 0.999 for every pair; a lower pair means `rqmd embed --rebuild` is
  the only correct upgrade path and the bump's changelog must say so. It also lists the Metal,
  CUDA and Vulkan build checks, the soak re-check and the release-notes review. The measurement
  is two `#[ignore]` tests in `crates/rqmd-llm/tests/engine_bump_gate.rs` that a maintainer runs
  by hand with the model present; CI runs only their model-free cosine and threshold tests. No
  runtime behaviour, fingerprint, chunking or index format changes, and no re-embed is needed.
- `rqmd eval --judgements <file>` scores search quality on your own index. It reads a judgement
  file (JSON, or JSONL for a `.jsonl` file) that names documents as `collection/path` with an
  optional graded relevance, runs each query in `bm25`, `vec` or `hybrid` mode, and reports
  nDCG@10, MRR@10, Recall@K and Hit@K with per-query latency percentiles, as text or with
  `--json`. `--k` sets the Recall and Hit cutoff, and `--no-rerank` and `--no-expand` apply to
  hybrid. It only reads the index. A malformed judgement file exits `1` with the reason; a judged
  document missing from the index is listed and left out of the scores, and the run exits `2`.
  `vec` and `hybrid` say so when the index has no embeddings or the backend cannot start. Plain
  `rqmd eval` is unchanged, byte for byte. The format is documented in
  [docs/CLI.md](docs/CLI.md#evaluating-search-quality), and the metric functions are
  `rqmd_core::eval_metrics`.
- `rqmd query --timings` (hidden from `--help`) prints, to stderr after the results, how long each
  stage of the query took and how much work it did: the keyword probe, query embedding, every
  vector-search pass (the `k` asked for, vectors fetched, how many were in scope, time in the
  index and time in the per-hit SQLite lookups), expansion, fusion, candidate resolution, section
  choice, reranking and result assembly. It is off by default; without it stdout, stderr, the exit
  code and the results are unchanged, and with it stdout and the results are unchanged. Search
  behaviour, SQL and the index format are untouched. `rqmd_core::Store::set_query_timings` and
  `take_query_timings` expose the same figures as `QueryTimings`. The numbers behind
  [#152](https://github.com/tylern91/rqmd/issues/152) are in
  [docs/research/2026-10-28-scoped-vector-search-timings.md](docs/research/2026-10-28-scoped-vector-search-timings.md).

### Changed
- The ORT embedding backend (`--features ort-backend`) now downloads `BAAI/bge-base-en-v1.5` at a
  pinned commit and verifies `onnx/model.onnx` and `tokenizer.json` against SHA-256 hashes, through
  the same cache, `HF_HUB_OFFLINE` and integrity path as the GGUF models
  ([#149](https://github.com/tylern91/rqmd/issues/149)). A mismatch fails with the file name and
  the expected hash, and the bytes are never loaded. The pin is the `main` head as fetched on
  2026-11-07, so the bytes are unchanged; the embed fingerprint is unchanged and nothing is
  re-embedded. Downloads now honour `HF_HOME` and `HF_ENDPOINT`, as the GGUF path does. See
  [docs/MODELS.md](docs/MODELS.md#ortbackend-ort-backend-feature).
- Perf: a vector search scoped to one or more collections no longer walks the collection for every
  nearest-neighbour hit ([#237](https://github.com/tylern91/rqmd/issues/237)). The per-hit lookup
  that maps a vector to its document now probes `idx_documents_hash` whatever the scope, where
  SQLite had searched the `(collection, path)` index once a collection filter was present (516 us
  against 5.4 us per lookup in a standalone SQLite check on a large collection). Results, their order and scores are unchanged, including which
  collection a hash shared across collections resolves to; the index, the embed fingerprint and
  chunking are untouched and no re-embed is needed.

### Fixed
- `rqmd mcp --daemon --allow-refresh` on a project-local `.rqmd/` index now warns on stderr, in the
  daemon log, about a collection that resolves outside the project directory, once per collection
  per process (#227). The daemon's child process runs with an explicit `--index-dir`, so it never
  knew the project directory and the warning added for `update`, `watch` and the stdio MCP server
  did not fire there. The launching process now passes its project directory on through a hidden
  `--external-root` option. Runs that are not a daemon, and explicit and global indexes, are
  unchanged.

### Removed
- The `eval` example of `rqmd-core` (`cargo run --example eval -p rqmd-core`), which read a
  `test/eval-docs` directory that is not in the repository and could not run.

## [0.33.0] - 2026-10-28

### Added
- `rqmd multi-get` and the MCP `multi_get` tool now say which entries of a pattern need a second
  look: an entry that matched no document, and a path entry that matched more than one (such as
  `README.md` present in several folders). The CLI prints one line per entry to stderr; MCP adds
  one `Note:` line per entry at the end of the response. stdout, exit codes, the documents returned
  and the tool schemas are unchanged. When the MCP 200-document or 4 MiB cap cuts a response, its
  note now also says how many documents were dropped. The rules for combining docid, glob and path
  entries are documented, with an example of each, in
  [docs/CLI.md](docs/CLI.md#multi-get-patterns) and [docs/MCP.md](docs/MCP.md#multi_get-patterns).
  `rqmd_core::resolve::resolve_multi_get_report` returns the same documents as
  `resolve_multi_get` together with that report.
- `rqmd mcp stop --force` kills a daemon that is still running after `SIGTERM` and the 5 second
  wait, then removes the pidfile. It sends `SIGKILL` only after checking that the pid is still
  the recorded daemon (alive, with the process start time the pidfile records), and refuses with
  the reason when the pid was reused, or when the pidfile was written by an older rqmd and has no
  start time. Without `--force` nothing changes: `stop` sends `SIGTERM` only, and if the process
  is still running after the wait it now says so and points at `--force` (exit `1`, pidfile kept
  as before). The pidfile gains a `process_start_unix` field; older pidfiles still parse. A
  daemon that is alive but not answering `/health` is no longer reported as a stale pidfile or
  have its pidfile deleted: `rqmd mcp status` reports it as running but not answering and
  `rqmd mcp stop` stops it. A live pid whose start time is not available (an older rqmd's pidfile, or a pid the OS will
  not report on) is reported the same way but never signalled and its pidfile is kept, where it used to be
  reported as "no longer running" and deleted; `rqmd mcp --daemon` refuses to start over it until
  you stop the process or delete the pidfile. See [docs/MCP.md](docs/MCP.md#daemon-lifecycle).

### Fixed
- A `multi-get` pattern with about 1,000 or more path entries no longer fails with the SQLite error
  `Expression tree is too large (maximum depth 1000)`. Path entries are now looked up in batches,
  and the result is the same as for the same entries split over several smaller calls. A repeated
  entry is looked up once, and more than 5,000 distinct path entries in one call is an error, so a
  single request cannot trigger an unbounded number of table scans. Glob entries
  are matched against one listing of the documents instead of one listing per glob.
- Commands that only read an index no longer create an empty one. Pointed at a directory with no
  index (a new `--index-dir`, or the global index before anything was added), `rqmd status`,
  `search`, `vsearch`, `query`, `get`, `multi-get`, `collection list`, `context list` and `ls`
  used to leave an empty `index.sqlite` and `tantivy/` behind and report an empty result. They,
  and `rqmd doctor`, now create nothing and say
  `` no index at <dir>; run `rqmd collection add <path>` to create one ``. `search`, `vsearch`,
  `query`, `get` and `multi-get` exit `1`; `status`, `doctor`, `collection list`, `context list`
  and `ls` exit `0`. `rqmd mcp` starts without creating an index, and its tools answer
  `` no index; run `rqmd collection add <path>` to create one `` (no directory, as MCP replies never
  disclose paths) until one exists (`status` as its result, the others as a tool error). `collection add`, `update`,
  `embed` and `init` create the index as before, and nothing changes for an existing index. See
  [docs/CLI.md](docs/CLI.md#exit-codes).
- `rqmd mcp stop`, `rqmd mcp status` and `rqmd mcp --daemon` now validate the pidfile before they
  signal anything. A pidfile that names pid 0 or 1, a number above `i32::MAX`, or the running
  `rqmd` process itself is treated as not there. A `/health` answer from a host that is not
  loopback counts as the daemon only when the process start time recorded in the pidfile also
  matches; otherwise the pid is treated as unverified and not signalled. A daemon started on a
  non-loopback address (`--allow-non-loopback`) is still found through its recorded start time.

## [0.32.1] - 2026-10-26

### Added

- Release archives and the Homebrew install now include `LICENSE` and `THIRD-PARTY-LICENSES.md`,
  the license texts of every crate and vendored C/C++ library compiled into the binary. The file
  is generated for each release, and a CI check fails on a dependency whose license is not
  accepted or whose license text is missing.

## [0.32.0] - 2026-10-25

### Fixed
- Changing or removing a file no longer drops the keyword-search entry of a different file whose path
  contains it. `rqmd update` and `rqmd collection remove` matched an entry by a token phrase over its
  path, so `docs/readme.md` (file `readme.md` in collection `docs`) also matched `proj/docs/readme.md`
  (file `docs/readme.md` in collection `proj`), and the second file stopped appearing in
  `rqmd search` until its content changed. An entry is now deleted only when its stored path is
  exactly the one being replaced or removed. No rebuild is needed: existing indexes work as they are,
  and an entry already lost returns the next time `rqmd update` re-indexes that file.

### Added
- The MCP `search` and `query` tools take `refresh: true`: before searching they run the incremental
  full-text pass `rqmd update` does, for the requested collections (all when none are named), so a
  file edited since the last update is found at once. The pass indexes for keyword search only, so
  vectors lag and `Pending embed` rises until `rqmd embed`. It never runs update hooks, is bounded
  by `RQMD_MCP_TOOL_TIMEOUT_SECS`, and holds the index lock for the pass only. While another process
  holds the lock, or the full-text index still needs its rebuild, the search still returns its
  results with a one-line `Note:`. Omitted or `false`, a call is unchanged. An implicit
  project-local `.rqmd/` index is not refreshed unless the server is started with `--allow-refresh`
  (`--no-refresh` turns the option off for any index). See
  [docs/MCP.md](docs/MCP.md#refreshing-before-a-search).
- `rqmd search --recency <half-life>`, `rqmd vsearch --recency <half-life>` and the MCP `search`
  field `recency` rank newer files higher, with the same factor, floor and half-life forms as
  `query`. Because these searches cut their matches to the limit first, they now gather the best
  4 x limit files (at most 200), weight them by age and re-sort before keeping the limit, so a
  recent file just below the plain cut can appear. Without the flag results are unchanged. No
  index change: it reads the mtime `rqmd update` already records. See
  [docs/CLI.md](docs/CLI.md#recency).

### Changed
- Dependency updates, all published at least 30 days ago: `dirs` 6 to 7 (the index and cache locations
  are unchanged on macOS), `encoding_rs` 0.8.35 to 0.8.42 (adds `simdutf8`, `core_detect` and
  `multiversion_no_op`), `serde_json` 1.0.150 to 1.0.151 and `libc` 0.2.186 to 0.2.189.

## [0.31.0] - 2026-10-25

### Added
- Source files in Go (`.go`), Rust (`.rs`), C# (`.cs`), Kotlin (`.kt`, `.kts`), Swift (`.swift`),
  HCL (`.tf`, `.tfvars`, `.hcl`) and SQL (`.sql`) are now chunked at declaration boundaries, like
  TypeScript, JavaScript, Java and Python already were. HCL chunks at top-level blocks and SQL at
  statements. The comments above a declaration, and Rust attributes, stay with it. Languages live in
  one registry, so another is one table entry and one `ast-<language>` cargo feature. See
  [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#ast-chunking-source-code).
- `rqmd status` now lists, after `Without:`, the indexed file extensions that have no grammar, with
  their document counts. Prose (`.md`, `.markdown`, `.mdx`, `.txt`) is not listed, and nothing is
  printed when every indexed file is covered.
- `rqmd watch [-c collection] [--interval SECS]` keeps the full-text index current while files
  change. It checks the collections every `--interval` seconds (default 5, minimum 1) and
  re-indexes one whose files changed, with the same rules as `rqmd update`. It indexes for keyword
  search only: it never embeds and never runs update hooks. It holds the index lock only while a
  pass runs, waits with a growing delay while another process holds it, stays paused while the
  full-text index needs its rebuild, and stops on `SIGINT` or `SIGTERM` (exit `130` or `143`). See
  [docs/CLI.md](docs/CLI.md#watching-for-changes).
- `rqmd query` now shows its stage on stderr while it works: `Searching keywords`, `Loading model /
  embedding query`, `Loading model / expanding query`, and `Reranking 4/N` with a live count. On a
  terminal the line repaints in place; under `TERM=dumb` each stage is a plain line. When stderr is not
  a terminal nothing is printed and the reranker is called once for all candidates as before, so
  stdout and piped output are unchanged. Ranking and scores are the same either way. See
  [docs/CLI.md](docs/CLI.md#colour-and-progress-output).
- `rqmd query`, `rqmd search` and `rqmd vsearch` take `--per-file N`, and the MCP `query` and `search`
  tools take `per_file`: up to `N` sections of each file instead of one, best first, capped at 5.
  The default of 1 is one result per file as before. `-n` and `limit` count sections, and a file
  listed more than once is labelled `section n of m`. See
  [docs/CLI.md](docs/CLI.md#sections-per-file).
- `rqmd query --recency <half-life>`, and the MCP `query` field `recency`, rank newer files higher:
  each score is multiplied by a factor of the file's modification time that falls from 1 to a floor
  of 0.5, with the part above the floor halving every half-life (`30d`, `2w` or `12h`). Old files
  are only down-weighted, never dropped. Off by default, and without it results are unchanged. No
  index change: it reads the mtime `rqmd update` already records. See
  [docs/CLI.md](docs/CLI.md#recency).
- `RQMD_MCP_IDLE_EXIT_SECS` makes `rqmd mcp --http` and `rqmd mcp --daemon` exit after that many
  seconds with no request. It is off unless set; `0` or a value that is not a whole number is an
  error before the server starts. Only requests to `/mcp` count: open event streams and health
  checks, including `rqmd mcp status`, do not, and a request still being answered keeps the server
  up. See [docs/MCP.md](docs/MCP.md#idle-exit).


### Changed
- `rqmd embed` now reuses a stored vector for any chunk whose text it already embedded under the
  same model, backend (`llama` or `ort`) and context size, not only for the chunks of an edited
  note. A chunk that appears in two documents is encoded once, even within one run, and the match
  does not depend on the chunking settings. `content_vectors.vector_key` is added automatically,
  in place, and `rqmd embed` fills it in for the vectors of the previous release as it starts,
  from stored metadata only. No re-embed is needed and the embedding fingerprint is unchanged. A
  vector written before `chunk_hash` existed has no key and is filled in when its document is
  next embedded.
- The first `rqmd embed` after upgrading re-embeds the files of the newly supported languages once,
  because their chunks and embedding fingerprint change. A file of up to 3,600 bytes reuses its
  stored vector instead of being encoded again. Files in languages that were already chunked keep
  their fingerprint byte for byte and are not re-embedded. Nothing else in the index changes and no
  rebuild is needed. The Cargo feature `ast-chunking` now turns on one feature per language
  (`ast-typescript`, `ast-go`, and so on), and a build can enable a single one.
- `rqmd vsearch` now shows the chunk of a file that matched the query, not the file's opening chunk.
  Results, scores and their order are unchanged.


### Fixed
- The `--timeout` documentation said loading models is not charged against the deadline. The
  models are downloaded before the clock starts, but each is loaded into memory inside the stage
  that first needs it, so that load counts. The code comment in `rqmd query` said the same.
- `rqmd status`, `rqmd doctor` and `rqmd embed` no longer treat a file whose extension is written in
  capitals, such as `.PY`, as needing a vector it can never get. They matched the extension without
  regard to case, while the chunker, which decides the fingerprint, matches it exactly, so such a
  file stayed pending after it was embedded.


## [0.30.0] - 2026-10-25

### Added
- `rqmd update` and `rqmd embed` now stop at the next safe point on `SIGINT`, `SIGTERM` or `SIGHUP`
  instead of being killed mid-write. `update` finishes the file in hand and saves what it has
  indexed; `embed` finishes the document in hand and checkpoints its vectors. Both print a resume
  hint and exit `130`, `143` or `129`, and a rerun continues from there. A second signal exits
  immediately. See [docs/CLI.md](docs/CLI.md#interrupting-update-and-embed).
- `rqmd collection add` and `rqmd update` now name the folders the built-in exclusions
  (`node_modules`, `vendor`, `dist`, `build`, `target`, `.cache`) left out, at the end of the summary
  line, for example `left out 2 folder(s) by the built-in rule (build/, node_modules/)`. Paths are
  relative to the collection root and at most five are named. Nothing is added when no folder was
  left out. `rqmd collection show` now lists the collection's ignore patterns.
- The MCP `status` tool now reports `Pending embed: N`, the number of documents that have no
  current embedding, so a client can tell when semantic results lag behind the BM25 index. The
  count is for the backend the server runs with and is labelled with it.

### Changed
- `rqmd update` no longer walks into the folders the built-in exclusions leave out, nor into hidden
  folders unless `--hidden` is set, so a large `node_modules` or `target` tree no longer slows it
  down. The set of indexed documents is unchanged.
- `rqmd collection add` now rejects a malformed `--ignore` pattern with an error that names it,
  before anything is stored, instead of silently excluding nothing. A malformed pattern already
  stored in a collection does not stop `rqmd update`; it prints a warning and the other patterns
  still apply.
- `rqmd status`, `rqmd doctor` and `rqmd embed` no longer read every document body to find the
  ones that need embedding. The query now uses `octet_length()`, which takes the size from the
  row header, so its cost no longer grows with the size of the corpus. On a 3000-document,
  340 MB test index it dropped from about 280 ms to about 5 ms with identical counts.
- `rqmd doctor`, `rqmd collection list`, `rqmd collection show`, `rqmd ls` and the MCP `status`
  tool count a collection's documents with `COUNT(*)` instead of loading every document row.
  The numbers shown are unchanged.
- `rqmd query --timeout` and the MCP tool timeout no longer discard results that already exist. If
  the deadline passes before reranking starts, or while it runs, `rqmd query` prints the results in
  fusion order, exits `0` and writes one `rqmd: warning: results were not reranked` line to stderr,
  and the MCP `query` result ends with one `Note:` line. Before, a deadline that passed before
  reranking failed (exit `124`, a `timed out` error). Pass `--timeout-strict` (CLI, requires `--timeout`) or `strict_timeout: true`
  (MCP, a new optional `query` input field) to keep the old failure for a deadline that passes
  before reranking. A deadline that passes before the first results exist still exits `124`.
- `rqmd collection add --name` and `rqmd collection rename` reject an empty name and a name that
  contains `/`, with the reason in the error. A `/` made `rqmd get <collection>/<path>` split the
  path in the wrong place.
- `rqmd collection add` for a name that already exists keeps the collection's update hook and its
  include/exclude setting; it used to reset both. The mask, ignore, hidden, gitignore and size
  settings still come from the new flags, and the command says that it is updating an existing
  collection.
- `rqmd collection rename` now waits for a running `embed` or `update`, as `collection remove`
  does, and prints the number of documents it re-indexed. The SQLite rows, the path contexts and
  the keyword index change together or not at all.

### Fixed
- Output is plain text when it is not a terminal. Before, `status`, `update`, `embed`, `doctor` and
  the index warnings wrote ANSI escapes into piped and redirected output. One gate now decides every
  escape, per stream, so stdout and stderr are checked separately. `NO_COLOR` turns colour off on a
  terminal, and `TERM=dumb` turns it off and prints `update`, `embed` and `collection add` progress
  as plain lines that end in a newline, a line each time a tenth of the work is done, instead of
  redrawing one line in place. See [docs/CLI.md](docs/CLI.md#colour-and-progress-output).
- The "embeddings are stale" warning now says to run `rqmd embed`, which re-embeds every document
  whose vectors are stale. It no longer asks for `rqmd embed --rebuild`, which clears every vector
  first.
- Editing a note, running `rqmd update` and then `rqmd embed` now reuses the unchanged chunks'
  vectors. Before, `update` dropped the edited note's old vectors straight away, so `embed` had
  nothing to copy and encoded every chunk again. `update` now keeps the vectors of the version an
  edit replaced until `embed` has embedded the new one, and `embed` removes them as its last step.
  Until then `rqmd doctor` does not count them as orphaned, and `rqmd embed --cleanup` leaves them
  alone. `documents.prev_hash` is added automatically, in place; no re-embed is needed and the
  embedding fingerprint is unchanged.
- `rqmd mcp --http` now closes open event streams when it receives SIGTERM or Ctrl-C. A client
  holding a `GET /mcp` stream open used to keep the process alive, so `rqmd mcp stop` could give
  up after its 5 s wait and leave the pidfile behind.
- `rqmd query`, `rqmd vsearch`, `rqmd similar` and the MCP `query` tool now list results that have
  exactly the same score in ascending `collection/path` order. Before, the order among tied results
  depended on hash-map iteration and indexing order, so a repeated query could return a different
  order, and a tie at the result cutoff or at an MCP page boundary could pick a different document.
  A document stored under two collections with identical content now resolves to the same
  collection every time. Scores are unchanged.
- `rqmd query` and the MCP `query` tool no longer hide a reranking step that did not happen. When
  the rerank model fails, returns a different number of scores than there are candidates, returns
  no usable score, or the active backend cannot rerank, results stay in fusion order as before,
  the exit code stays 0, and `rqmd query` prints one `rqmd: warning: results were not reranked`
  line on stderr while the MCP result ends with one `Note:` line. Neither line carries a path or
  the error text; `RUST_LOG=warn` shows the error. Stdout, JSON output and the MCP tool schema are
  unchanged.
- After `rqmd collection rename`, keyword search scoped to the new name (`-c new`) found nothing
  and `-c old` still matched, and a later edit to a document listed it twice in unscoped results.
  The rename now re-indexes only that collection's keyword entries; vectors are keyed by content
  hash, so nothing is re-embedded and the index format is unchanged. Entries that an earlier
  rename left under a name no collection uses are removed in the same pass.
- `rqmd collection rename` now moves the collection's path contexts to the new name. They stayed
  under the old name and stopped applying.
- `rqmd collection remove` now deletes the collection's path contexts. They survived the removal
  and attached themselves to any later collection with the same name.
- Keyword search scoped to a collection (`-c`, MCP `collections`) came back short or empty when
  many files of other collections, under a directory named like the scope, scored higher. The
  scope is now the exact set of the collection's active documents, applied before the result
  cut, so the result is as full as the collection allows. Scores, ranking and the index format
  are unchanged.

## [0.29.0] - 2026-10-25

### Security
- Update `rmcp` to 3.6.0 ([GHSA-4432-vg92-fqh6](https://github.com/modelcontextprotocol/rust-sdk/security/advisories/GHSA-4432-vg92-fqh6),
  high): the Streamable HTTP server transport, which `rqmd mcp --http` uses, let an unauthenticated
  client grow a tool-schema cache without bound until the daemon ran out of memory. 3.6.0 was
  published four days before this change, so it is an explicit exception to the 30-day soak. The
  MCP tool names and input schemas are unchanged. A `POST /mcp` that has no session id and is not
  `initialize` now gets `400` instead of `422`.
- Update `rustls-webpki` to 0.103.16 and `webpki-root-certs` to 1.0.10 (RUSTSEC-2026-0382 and
  RUSTSEC-2026-0383). Both crates stay in `Cargo.lock` through optional features and the
  `ort-backend` build script, not in the default build, so `cargo audit` no longer reports a
  vulnerability. The new versions are under 30 days old, an explicit exception to the soak.

### Changed
- Model downloads no longer build a second, unused HTTP client. `hf-hub` is now built without its
  default `ureq` feature, so the default build no longer compiles `ureq`, `webpki-roots`, `rustls`
  or `rustls-webpki`. Downloads still use the platform TLS stack through `reqwest`, which
  `rqmd-llm` now enables directly. The `ort-backend` build still compiles `ureq` for `ort-sys`.
- Patch updates to `anyhow` (1.0.104), `serde` (1.0.229), `clap` (4.6.7) and `tokenizers`
  (0.23.2, which pulls in `daachorse` 3.0.3). Every new version is over 30 days old.
- The minimum supported Rust version is now 1.99, the newest stable release. Older Rust releases no
  longer receive upstream fixes. Homebrew installs are unaffected; `cargo install` and source builds
  need Rust 1.99 or newer. The Nix dev shell takes its `rustc` from an updated `nixpkgs` input.

### Added
- The MCP tools `get`, `multi_get`, `query`, `search` and `status` now declare `readOnlyHint: true`
  in their tool annotations. Clients such as Claude Code use that hint to run read-only MCP tools
  in plan mode without an approval prompt. Tool names, descriptions and input schemas are
  unchanged. `openWorldHint` stays unset, because `query` may download models on first use.

### Fixed
- `rqmd update` now forwards `SIGINT`, `SIGTERM` and `SIGHUP` to a running update hook. Before, stopping
  rqmd (a service manager, a closing terminal, `kill`) left a hook that runs in its own process group
  going after rqmd had exited. The hook gets 5 seconds to exit before it is killed, and rqmd exits
  with `130`, `143` or `129`.
- `rqmd mcp --http` no longer answers `403 host not allowed` to HTTP/2 requests. An HTTP/2 client
  names its host in the `:authority` pseudo-header instead of a `Host` header, which the host
  check ignored. The check now reads either, and refuses a request whose `Host` header and
  authority differ. HTTP/1.1 behaviour is unchanged.

## [0.28.1] - 2026-10-19

### Fixed
- A full `rqmd update` now rebuilds an outdated full-text index even when a collection's directory
  is missing or a file could not be read. Before, any such skip blocked the rebuild, so the "full-text
  index predates the current tokenizer" warning came back after every update.

## [0.28.0] - 2026-10-13

### Changed
- Editing part of a long note no longer re-embeds all of it. `rqmd embed` keeps a hash of each chunk's
  text, and a chunk whose text is unchanged reuses the stored vector instead of being encoded again,
  so only the edited chunks go through the model. The result is the same as a full re-embed.
- The query and passage prompt prefixes are now part of the embedding fingerprint, so changing either
  one marks existing embeddings as needing a refresh.
- **One-time re-embed:** the fingerprint changed, so the first `rqmd embed` after upgrading re-embeds
  every collection once. `rqmd doctor` reports the existing vectors as stale until then.
- `content_vectors.chunk_hash` is added automatically. Vectors written before this release have no
  chunk hash; they are never reused and are filled in as their documents are re-embedded.

## [0.27.0] - 2026-10-13

### Added
- A document's frontmatter `tags` and `aliases` are now indexed in their own full-text field
  that ranks above a plain body mention, so `rqmd search telecommuting` finds a note tagged
  `telecommuting` ahead of notes that only mention the word once. The terms also stay in the
  body text, so a document's content hash and its embeddings are unchanged.

### Changed
- The full-text index schema gained a field. After upgrading, run a full, unscoped `rqmd update`
  once: it rebuilds the index with the new field, and `rqmd query`, `rqmd doctor` and scoped
  updates warn until that has happened. An index built before this release keeps working in
  the meantime, without the weighted field.

## [0.26.0] - 2026-10-13

### Added
- `rqmd collection add --respect-gitignore` skips files matched by the `.gitignore` files inside
  the collection tree. It is off by default, so no existing collection loses documents, and it
  is stored with the collection and applied by every later `update`.
- `rqmd collection add --max-file-bytes N` skips files larger than `N` bytes (default 10 MiB,
  also applied to existing collections). The `collection add` and `update` summaries count them
  as `N over the size limit`, and a file that grows past the limit is removed from the index on
  the next `update`.
- `collection show` prints both settings.

### Changed
- Two nullable columns, `store_collections.respect_gitignore` and
  `store_collections.max_file_bytes`, are added automatically.

## [0.25.2] - 2026-10-13

### Changed
- A keyword query of four or more plain terms, such as `what went wrong with the launch`, now
  drops common English filler words (`what`, `with`, `the` and similar) before it is parsed, so
  the content words decide the ranking. Queries with quotes, operators, field syntax or fewer
  than four terms are parsed exactly as typed, terms containing CJK text are never removed, and
  a query made only of filler words keeps its original text.

## [0.25.1] - 2026-10-13

### Changed
- Embedding a batch of chunks now builds one model context for the whole batch instead of one
  per chunk. On the built-in `rqmd bench` sample, embedding throughput rose from about 80 to
  about 134 texts per second (7.5 ms per text instead of 12.5 ms), with vectors unchanged.

## [0.25.0] - 2026-10-13

### Added
- The MCP `query` and `search` tools take an optional `offset` to fetch the next page of
  results. It is capped at 1000 like `limit`, an `offset` past the last result returns an empty
  page, and a page that has more results after it ends with the `offset` to pass next. Omitting
  `offset` returns the same results as before.

## [0.24.0] - 2026-10-13

### Added
- `rqmd update --full` re-reads and re-hashes every file, ignoring the recorded size and mtime
  described below.

### Changed
- `rqmd update` no longer reads or hashes a file whose size and mtime match what it was last
  indexed from; it counts the file unchanged straight from `stat`. On 20,000 unchanged files
  that took about 0.9 s instead of about 2.8 s. A mismatch falls back to the content hash, which
  stays the source of truth, and a file modified within the last 2 seconds is never skipped.
  The stat is taken before the file is read, so a write landing in between is caught on the next
  run.
- `collection add` records the same stat, so the first `update` after adding a collection
  already skips unchanged files.
- Two nullable columns, `documents.size` and `documents.mtime_ns`, are added automatically. An
  existing index has none, so the first `update` after upgrading reads every file once and
  records them; no document is re-embedded.
- A same-size edit that also preserves the mtime (for example restored with `cp -p`) is not seen
  by a plain `update` until `rqmd update --full`.

## [0.23.0] - 2026-10-04

### Fixed
- Japanese, Chinese and Korean text is now searchable by substring. The full-text analyzer
  treated an unspaced run of Han/kana/Hangul as one word: matchable only as a whole, and dropped
  entirely past 40 bytes, so `rqmd search 東京都` found nothing in a document containing
  `私は昨日東京都庁を訪れました`. CJK runs are now split into overlapping bigrams at index and
  query time. Latin-script tokenization, the field weights and the NFC normalization are
  unchanged. A single-character query matches only where that character stands alone, and CJK
  postings are larger than word-level ones.

### Changed
- **One-time full-text rebuild.** Existing indexes were built by the old tokenizer, so the next
  full `rqmd update` (unscoped, and clean) rebuilds the Tantivy index from the stored document
  text and prints `Rebuilt the full-text index with CJK-aware tokenization.` Until then CJK
  queries can miss, and `rqmd search`/`query`/`doctor` warn; Latin-script search is unaffected.
  A collection-scoped update does not rebuild, because the rebuild reads stored text that only a
  full pass is guaranteed to have repaired. The tokenizer version lives in `store_config` under
  `fts_tokenizer_version`; an index with no documents is never reported as pending.
- The Tantivy index of a CJK-named file is now replaced and deleted correctly: its path is
  tokenized by the same analyzer on both sides.

---

## [0.22.0] - 2026-10-04

### Changed
- A markdown chunk that starts partway down a pipe table now begins at a whole row and repeats the
  table's header and separator rows, so its embedding knows what the columns are. Cuts inside a
  table already landed between rows; what was missing was the header, which only the first chunk
  of a long table had. A chunk that starts inside the header is extended back to the table's first
  row. Tables inside code fences, and headers longer than 800 characters, are left alone. Other
  documents chunk exactly as before.
- **Re-embedding.** The embedding fingerprint of every non-AST path (markdown, text and any other
  extension the AST chunker does not handle) changes, so `rqmd embed` re-embeds those documents
  once and `rqmd doctor` / `rqmd status` report them as stale until it does. The fingerprint
  cannot depend on a document's content, so documents without tables are re-embedded too, to
  identical vectors. AST-chunked source files keep their vectors.

---

## [0.21.1] - 2026-10-04

### Fixed
- Query expansion no longer lets the model switch language. The prompt now says to write all
  three lines in the query's language, and an expanded `lex:`/`vec:`/`hyde:` line whose script
  family differs from the query's (Latin against Han/Kana/Hangul, either way) is dropped, so a
  Japanese `lex:` line cannot stand in for an English query's keywords. Languages that share a
  script are not distinguished. See [CLI.md](docs/CLI.md#query-syntax-and-expansion).

---

## [0.21.0] - 2026-10-04

### Changed
- The llama.cpp backend now retries a model on the CPU, with a warning, when loading it on the
  GPU fails — a driver mismatch, an unsupported GPU, or no memory left for the weights. Each
  load also creates and drops one throwaway context, because the KV cache is allocated there:
  a GPU that fits the weights but not the context used to fail on the first real call and now
  falls back at load time. The layer count that worked is kept, so an idle-eviction reload does
  not try the GPU again. If the CPU load fails too, the error reports both causes.
  `RQMD_FORCE_CPU=1` is unchanged and loads once on the CPU.
- A GPU failure that aborts the process inside ggml/Metal rather than returning an error cannot
  be caught; that case still needs `RQMD_FORCE_CPU=1`.

---

## [0.20.0] - 2026-10-04

### Added
- `rqmd query --timeout SECS` and `rqmd embed --timeout SECS` stop with exit `124` once the
  deadline has passed. The clock starts after the index is open and is checked between stages
  (before the query embedding, query expansion, each expanded sub-query and rerank; before each
  document when embedding). A model call already running is not interrupted. A timed-out `query`
  leaves the index untouched; a timed-out `embed` saves what it has embedded, and a rerun
  resumes. `search` and `vsearch` take no `--timeout`: each is a single index lookup. See
  [CLI.md](docs/CLI.md#timeouts).
- MCP `query` calls are bounded by `RQMD_MCP_TOOL_TIMEOUT_SECS` (default 120), counted from the
  moment the call holds the model store, so waiting behind another `query` or loading models
  does not use it up. A call past the deadline returns a `timed out after …` error at the next
  stage boundary instead of holding the model store for as long as the query takes.
- `rqmd-core` gains `Deadline` and `TimedOut`, and
  `Store::hybrid_query_multi_with_deadline`; `hybrid_query_multi` is unchanged and runs without
  a deadline.

---

## [0.19.0] - 2026-10-04

### Added
- `rqmd update` kills a collection's `update_command` hook after `RQMD_HOOK_TIMEOUT_SECS`
  (default 300). A hook that hung — a `git pull` against an unreachable remote — used to block
  the whole run. When stdin is not a terminal the hook runs in its own process group and the
  entire group is killed; on a terminal only the hook's shell is, so Ctrl-C and credential
  prompts keep working.
- `rqmd update` lists every failed or timed-out hook at the end of the run. Indexing of all
  collections still completes first.
- `rqmd embed` skips a document whose embedding fails, leaves that document's existing vectors
  in place, and lists the skipped documents at the end. It stops after five consecutive
  failures, which indicate a model or GPU fault rather than a bad document; vectors embedded up
  to that point are saved.

### Changed
- **Exit codes.** `rqmd update` and `rqmd embed` now exit `2` when they finish but some work
  failed (hooks that failed or timed out, documents that could not be embedded). They exited
  `0` after a hook failure, and `1` — with nothing after the failing document embedded — after
  an embed failure. Scripts that treat any non-zero status as fatal now see `2` for a partial
  success; see [CLI.md](docs/CLI.md#exit-codes).
- A superseded document's old vectors are now evicted only after its new embedding succeeds,
  and are queued for deletion in the same iteration, so a checkpoint cannot separate the new
  rows from the delete that replaces the old ones. If a document's vectors fail to add to the
  index partway through, the ones already added are removed instead of being left without a
  database row.

---

## [0.18.0] - 2026-10-04

### Changed
- MCP `search`, `get`, `multi_get` and `status` no longer serialize behind one mutex. They are
  served from a pool of read-only store handles (`RQMD_MCP_FTS_READERS`, default `min(4, cores)`,
  range 1–16), so two clients issuing read-only calls overlap instead of adding their latencies.
  A handle poisoned by a panicking request is reused rather than failing every later call.
- Every MCP tool call now runs on tokio's blocking pool instead of an async worker. The handlers
  were synchronous, so a call waiting on a store lock or a long llama.cpp inference pinned a
  worker thread; enough of them starved the runtime, including `/health`, whose 500 ms client
  timeout could then make the daemon look stale.
- `query` is still one call at a time: its models need exclusive access and a copy per request
  would multiply a multi-gigabyte footprint. It no longer delays `search`/`get`/`status`.
  See [MCP.md](docs/MCP.md#concurrency).

---

## [0.17.6] - 2026-10-04

### Fixed
- MCP `get` and `multi_get` no longer return an unbounded document body. Without `max_lines`
  they now stop at 2000 lines, each document is capped at 256 KiB even when `max_lines` is
  given (a single minified line defeated any line cap), and `multi_get` stops at 4 MiB for the
  whole response, listing how many matched documents were omitted. A cut-short response ends
  with a `[truncated: …]` note so the caller knows to page with `from_line`/`max_lines`.
- MCP `status` no longer reports the index directory or any collection's filesystem path, which
  typically embed the OS username. It still reports document, vector and per-collection
  document counts; `rqmd status` on the CLI is unchanged.
- `rqmd mcp --http --host ::1` now binds. The address was built as `::1:8181`, which is not a
  valid socket address. IPv6 literals are accepted bare or bracketed, canonicalised, and
  allowed as `Host: [::1]:<port>`/`Origin: http://[::1]:<port>`; the daemon's health check,
  pidfile checks and status output bracket them too, so `--daemon --host ::1` no longer starts
  and then reports failure.

### Documentation
- `docs/CLI.md` and `docs/MCP.md` document the accepted `--host` shapes and the `get`/`multi_get`
  size caps.

---

## [0.17.5] - 2026-10-04

### Fixed
- The index write lock no longer treats a live process owned by another OS user as dead.
  Liveness used `kill -0` and read any failure as "no such process", so two accounts sharing an
  index (for example over a network mount) could reclaim the lock from a running
  `rqmd embed`/`update`. It now calls `kill(pid, 0)` directly and only `ESRCH` means the
  process is gone; `EPERM` and any unexpected errno count as alive. A pid file holding `0` or a
  value that does not fit `pid_t` is rejected as unidentified instead of being signalled as a
  process group.
- Reclaiming a stale lock is now a single-winner operation. Acquire, reclaim and release run
  inside a short `flock` critical section on `.rqmd-write.lock.guard`, so two writers can no
  longer both observe the same stale lock, both remove it and both believe they hold it. A lock
  directory that has no readable pid yet is treated as busy for five seconds rather than
  stale, which closes the gap between creating the directory and writing the pid. Mixed
  versions: a binary older than this release does not take the guard, so the guarantee holds
  between binaries that include it.
- A lock written on a different host is never reclaimed automatically, since its pid says
  nothing about liveness on this machine.

### Added
- `rqmd unlock` removes the write lock left by a crashed or hung `embed`/`update` — the lock
  error used to tell you to `rm -rf` the directory, which is unsafe if the holder is merely
  slow. It removes a lock only when the holder is provably dead. A live holder is refused while
  it has made progress within `RQMD_LOCK_STALE_SECS` (default 600), even with `--force`; one
  with no progress for longer needs `--force` plus an interactive confirmation (or `--yes`).
  `embed` and `update` now write a throttled heartbeat per document so a slow holder can be
  told apart from a hung one.

---

## [0.17.4] - 2026-09-28

### Security
- `rqmd update` no longer runs a collection's `update_command` hook when the index was picked
  up implicitly from a project-local `.rqmd/` in the current directory — that hook's command is
  chosen by whoever set up the repo you're in, not necessarily you. Explicit
  (`--index-dir`/`RQMD_INDEX_DIR`) and global (`~/.cache/rqmd/`) indexes still run hooks by
  default; pass `rqmd update --run-hooks` to opt a project-local index's hooks back in. See
  [SECURITY.md](SECURITY.md#update-hook-trust).
- MCP `search`/`query`'s client-supplied `limit` is now clamped to `1..=1000`. Previously an
  unclamped `limit` above 5000 combined with a `collections` filter panicked inside
  `rqmd-core`'s scoped-search overscan calculation, poisoning the store mutex and leaving
  `search`/`get`/`multi_get`/`status` broken until the daemon restarted.
- The collection walker no longer follows a symlink whose real target resolves outside the
  collection root — previously such a symlink was indexed (and served by MCP `get`) as if it
  belonged to the collection.
- `rqmd get "#"` (an empty docid) and `get`/`similar` by path now correctly reject/exclude,
  instead of an empty docid matching an arbitrary document and a path lookup being able to
  serve a document whose file was already deactivated (deleted on disk).

### Fixed
- Scoped `search`'s overscan calculation no longer panics for a `limit` above the 5000
  overscan cap — it now falls back to no overscan for that request instead of crashing.

---

## [0.17.3] - 2026-09-28

### Fixed
- BM25 full-text search now normalizes text to Unicode NFC at both index time (document
  title/body) and query time. Tantivy's default tokenizer treats a combining mark as a token
  separator, so the same text encoded as NFD (decomposed, e.g. "impôt" as `o` + a combining
  circumflex) tokenized differently from its NFC (composed, single-codepoint) form — a document
  indexed in one form could silently miss a query in the other. `filepath` is intentionally not
  normalized here; see the `normalize_nfc` doc comment in `fts.rs` for why.
  **Note for existing indexes**: this only takes effect for a document the next time it's
  newly indexed or its content changes — `rqmd update` skips the FTS write entirely for a file
  whose hash is unchanged, so content already indexed in NFD form keeps its old, unnormalized
  Tantivy entry until that file's content changes on disk or its collection is removed and
  re-added. There's no dedicated "reindex FTS only" command to force this today.

### Added
- New dependency: `unicode-normalization` (rqmd-core), used only for the NFC normalization above.

---

## [0.17.2] - 2026-09-28

### Fixed
- `rqmd vsearch` and `rqmd similar` no longer load a full document body for every raw vector
  hit while widening their candidate pool — only for the final result set. On a scoped
  `vsearch` over a small collection, the previous behavior could read nearly the whole index's
  document bodies into memory on each widening pass.
- A vector search scoped to one collection now correctly finds that collection's own copy of
  content shared with another collection (`content_vectors` is keyed by content hash, so two
  documents in different collections with identical content share one vid). Previously,
  resolving that vid picked an arbitrary one of the two documents with no collection
  constraint, and the scoped search discarded a mismatch instead of finding its own copy —
  silently losing a genuine in-scope match.
- Query expansion (`rqmd query`'s `lex:`/`vec:`/`hyde:` generation step) now skips a line that
  exactly repeats an earlier line of the same kind, or repeats the original query outright.
  Previously a repeated line re-ran the same FTS/vector search for zero new candidates each
  time.

---

## [0.17.1] - 2026-09-27

### Changed
- Dependency upgrade round, targeting only stable releases published at least 30 days before
  this release (no pre-releases, no yanked versions): `rusqlite` `0.33` -> `0.40.2` (bundled
  SQLite `3.48.0` -> `3.53.2`), `sha2` `0.10` -> `0.11`, `tree-sitter` `0.25` -> `0.26.13`,
  `dirs` `5` -> `6` (rqmd-cli), `llama-cpp-2`/`llama-cpp-sys-2` `0.1.150` -> `0.1.154`, plus
  patch/minor bumps to `tokio` (also fixes a Windows MSRV regression introduced upstream in
  `1.53.0`), `clap`, `regex`, `globset`, and `usearch`. `ort` stays pinned at
  `=2.0.0-rc.12`: there is no stable 2.x release yet, and the next candidate (`rc.13`) trades a
  real build break (CoreML has no Linux/Windows link target) for no security or correctness
  gain over `rc.12` (no advisories against either, per OSV).
- Workspace resolver set to `"3"`, which keeps transitive dependencies that need a newer Rust
  than this project's MSRV (1.88) from being pulled in by a routine `cargo update`.
- Removed `indicatif` (rqmd-cli) and `dirs` (rqmd-mcp): unused in either crate. Dropped
  `tokenizers`' `http` feature (rqmd-llm, `ort-backend` only): rqmd never calls
  `Tokenizer::from_pretrained`, and dropping it removes a duplicate `hf-hub 0.4.3` and `ureq`
  from the dependency graph.
- **If you run `rqmd mcp` as a background daemon, stop it before installing this release**
  (`rqmd mcp stop`), then start it again afterwards. This avoids an old SQLite 3.48 process
  sharing a live WAL file with a new SQLite 3.53 writer during the upgrade.

### Fixed
- A collection's rebuildable-vid lookup now correctly recovers vids above `i64::MAX` instead of
  erroring out, a side effect of the `rusqlite` upgrade (`u64`/`usize` reads moved behind a
  feature flag rusqlite no longer enables by default; the fix reads the column as `i64` and
  casts back, matching every other vid read/write in the file).

---

## [0.17.0] - 2026-09-26

### Changed
- `rqmd-mcp`'s `rmcp` dependency bumped `2.2.0` -> `3.4.1`, adding support for the `2026-07-28`
  MCP protocol revision (stateless `server/discover`, standard HTTP headers) alongside the
  existing legacy session-based clients, which negotiate and behave unchanged. Only code change
  needed: `rmcp::model::ServerInfo` (deprecated in rmcp 3.4.0) -> `ServerConfig`.

---

## [0.16.5] - 2026-09-25

### Fixed
- `release.yml` now asserts `[workspace.package]` version matches the tag it's about to cut
  (`scripts/check-version-sync.sh --expect`) *before* creating the tag or GitHub Release —
  closes the gap where a skipped release (e.g. an unapproved bot-PR CI run) let a later
  release compute a stale tag against a newer commit, publishing a Release with no matching
  binary (v0.16.3 shipped empty after PR #76's release run went unapproved and PR #80 bumped
  Cargo.toml again before it ran).

### Changed
- `actions/create-github-app-token@v3`'s deprecated `app-id` input replaced with `client-id`
  (reads the new `HOMEBREW_APP_CLIENT_ID` repo variable) in `release.yml` and
  `publish-assets.yml`.

---

## [0.16.4] - 2026-09-24

### Changed
- `target/` growth is now bounded on two fronts. `[profile.dev]` and
  `[profile.dev.package."*"]` set `debug = false`, since day-to-day
  `cargo build`/`test`/`clippy` runs don't need debug symbols and skipping
  them cuts `deps/`/`.fingerprint/` size per crate. `scripts/clean-target.sh`
  gained a hash-group sweep: once a newer `.fingerprint` hash appears for a
  crate, older sibling hashes (and their matching `deps/`/`build/` outputs)
  are removed once they've sat untouched for `--grace-hours` (default 24) —
  a crate's only current fingerprint is never swept, so pruning never forces
  an unnecessary rebuild. New `--grace-hours N` and `--no-hash-sweep` flags.

## [0.16.3] - 2026-09-24

### Security
- Bumped `rmcp` from `1.8.0` to `2.2.0` in `rqmd-mcp`, clearing 3 open code-scanning alerts:
  CVE-2026-63127 (HIGH, OAuth token impersonation via missing resource-field validation),
  CVE-2026-63128 (HIGH, DoS via unauthenticated session table leak), and CVE-2026-64684
  (MEDIUM, sensitive HTTP headers leaked on cross-origin redirects). No source changes were
  required — the major version bump did not touch the `ServerHandler`/`#[tool_router]`/
  `StreamableHttpService` surface this crate uses.

## [0.16.2] - 2026-09-24

### Fixed
- `rqmd status`/`rqmd doctor` no longer report a permanently-stuck "1 hash pending"
  that `rqmd embed` could never drain. `content` previously conflated embedding
  identity (`content.hash = content_hash(indexed_text)`) with retrieval payload
  (`content.doc` held the first document's raw text to claim a hash, via
  `INSERT OR IGNORE`), so documents sharing a hash could silently serve another
  document's raw body — up to ~3,300 documents in the live index. `documents` now
  has its own `raw` column, `content.doc` holds only `indexed_text`, and
  `upsert_content` self-heals via `INSERT ... ON CONFLICT(hash) DO UPDATE` instead
  of overwriting on `OR REPLACE` (which would have cascade-deleted every document
  row sharing that hash).
- `count_docs_needing_embed` now evaluates pending status per content hash instead
  of per document row: a hash is satisfied once *any* document sharing it has a
  vector at the fingerprint its own path expects, matching how `content_vectors`
  is actually keyed (`(hash, seq)`, one fingerprint per hash). Previously a hash
  shared between an AST-eligible and a non-eligible path could never be marked
  fully embedded, since the single stored fingerprint could never match both
  paths' expectations simultaneously.
- `rqmd embed`'s per-document todo-selection now uses the same hash-level
  "satisfied by either route" rule (`db::hash_needs_embed`) as the pending
  counter above, instead of a per-document fingerprint check — the previous
  mismatch caused indefinite re-embed/evict churn on shared hashes while
  `rqmd status` falsely reported 0 pending.
- `rqmd update` now only marks the index as backfilled for the raw/indexed_text
  split after an unscoped run that touched every document cleanly; a run with a
  missing directory, an invalid glob, a zero-match mask, or a per-file failure no
  longer certifies a backfill it didn't actually finish.
- Corrected `warn_if_raw_backfill_pending`'s message: `rqmd update` alone repairs
  `documents.raw`/`content.doc`, but pre-fix embeddings still contain frontmatter
  until `rqmd embed --rebuild` is also run.

## [0.16.1] - 2026-09-23

### Fixed
- `rqmd embed -c <collection> --rebuild` no longer deletes the shared `hnsw.usearch`
  index outright. A scoped rebuild now evicts only the named collection's own vectors
  from the HNSW graph before clearing them from the database, so vector search for
  every other collection survives the rebuild. Previously any scoped `--rebuild` wiped
  the whole index, silently breaking `query`/`vsearch` for unrelated collections.
- `clear_vectors_for_collection` no longer deletes `content_vectors` rows for a hash
  that is still actively referenced by another collection. `content_vectors` is
  content-addressed rather than collection-scoped, so two collections indexing the
  same file (a vendored `LICENSE`, a shared `README`) previously lost that file's
  vector on either collection's scoped rebuild, independent of the HNSW bug above.

---

## [0.16.0] - 2026-09-22

### Added
- `rqmd embed --cleanup`: reclaims orphaned `content_vectors` rows and `content` rows
  referenced by no document, then `VACUUM`s the database. No model load, no re-embed —
  unlike `--rebuild`, which remains the remedy for a stale chunking/model fingerprint.

### Fixed
- `Store::flush` now persists `hnsw.usearch` atomically (temp file, `fsync`, then rename)
  instead of truncating the live file in place. A crash mid-flush previously left a torn
  or zero-length file that `Store::open` silently treated as an empty index, losing every
  embedding.
- `rqmd collection remove` now takes the index write lock and evicts the removed
  collection's vectors from the HNSW index before purging it from the database, closing a
  leak where purged vectors stayed in `hnsw.usearch` invisible to `doctor`'s orphan count.

### Security
- Bump `rustls` to `0.23.45` ([RUSTSEC-2026-0285](https://github.com/rustls/rustls/security/advisories/GHSA-2mjx-qc3c-rqvc)):
  `rustls` 0.23.41 accepted TLS 1.3 handshake messages sent at the wrong encryption level
  when packed into the same record as a key-changing message. Closes #72.
- Bump `cxx` to `1.0.202` (unsound `let_cxx_string!`, RUSTSEC-2026-0202), and `chacha20`/`der`
  to their unyanked patch releases (`0.10.2`/`0.8.2`), clearing three `cargo audit` warnings.
  `number_prefix` (unmaintained, no newer release exists), `paste` (unmaintained), and `lru`
  (unsound, blocked by `tantivy 0.26.1`'s `lru = "^0.16.3"` pin) remain — fixing them requires
  bumping a parent crate and is out of scope for this release.

---

## [0.15.0] - 2026-09-04

### Changed
- `rqmd-cli`: `ast-chunking` is now a **default** feature. Every published release binary
  has always built with default features only (`cargo build --profile dist -p rqmd-cli
  --locked` in `publish-assets.yml`), so no official release — and no `brew install rqmd` —
  has ever shipped AST-aware chunking; `rqmd status` reported `AST Chunking: not available`
  on every install regardless of local rebuilds. Adds five tree-sitter grammar dependencies
  (`tree-sitter`, `-typescript`, `-javascript`, `-java`, `-python`) to the default build,
  increasing compile time. Opt out with `--no-default-features` if you don't need
  declaration-boundary chunking for source code.

## [0.14.0] - 2026-09-03

### Fixed
- `embed_fingerprint`: made path-scoped and AST-chunking-feature-aware. Previously it hashed
  only `model` + chunk-size/overlap/strategy-version, so a binary built without the
  `ast-chunking` cargo feature could silently re-chunk source files with the markdown regex
  chunker under the *same* fingerprint an AST-enabled binary would use — the staleness-detection
  mechanism had no way to see the change. The fingerprint now appends an AST marker only for
  paths with an AST-eligible extension (`ts`, `tsx`, `js`, `jsx`, `mjs`, `cjs`, `java`, `py`)
  when the feature is compiled in.
  - **Markdown and text vectors are unaffected and will not be re-embedded** — the base
    fingerprint is byte-identical to before.
  - **Source-code vectors under an AST-eligible extension will re-embed** the next time
    `rqmd embed` runs, since they now compute a different fingerprint (~48.7k vectors observed
    on the reference index, ~6h incremental re-embed).

---

## [0.13.4] - 2026-09-03

### Fixed
- `rqmd query`/`vsearch` emitted a false-positive "embeddings are stale" warning whenever any
  orphaned `content_vectors` row (left behind by document removal, unreachable by every query
  path) carried an old `embed_fingerprint` — even when every vector actually reachable from an
  active document was current. `warn_if_fingerprint_stale` now checks a new
  `fingerprint_breakdown_active` query, scoped to vectors referenced by an active document, so
  orphaned rows no longer trigger the warning or its misleading `--rebuild` suggestion.

---

## [0.13.3] - 2026-09-03

### Fixed
- Two concurrent `rqmd embed`/`rqmd update` processes opening the same index could compute
  the same `next_vid` floor and then allocate vids independently, corrupting `content_vectors`
  and the HNSW graph. A new advisory `IndexLock` (mkdir-atomic + PID-liveness check) now
  serializes writers for the lifetime of `run_embed`/`run_update`: a live second holder fails
  fast naming the blocking PID, and a dead holder's lock is automatically reclaimed.

---

## [0.13.2] - 2026-09-03

### Fixed
- `VectorIndex`'s `next_vid` allocator could reissue a vid still held by a live vector: both
  `load()`'s `size()`-based derivation and `Store::open()`'s `MAX(content_vectors.vid)`
  reconciliation under-count once a non-highest vid is removed while higher vids stay live,
  causing `rqmd embed` to fail with `UNIQUE constraint failed: content_vectors.vid` or
  `usearch add: Duplicate keys not allowed`. `VectorIndex::add()` now self-heals past a
  collision by advancing `next_vid` and retrying (bounded), and a persisted monotonic
  `next_vid` high-water-mark in `store_config` gives `Store::open()` a floor that survives
  hard-deleted `content_vectors` rows, so a historically-issued vid is never reissued.

---

## [0.13.1] - 2026-09-02

### Fixed
- `deactivate_missing_documents` soft-deletes documents but never evicted their vectors from
  `content_vectors`/HNSW. `update_one_collection`'s prune step now hash-reference-counts across
  all collections (`hashes_for_paths` + `hash_referenced_by_active_document`) and only reclaims a
  hash's vectors once no active document anywhere still references it, closing an orphan-vector
  leak that would otherwise silently degrade ANN recall over time.

---

## [0.13.0] - 2026-09-02

### Fixed
- `embed_fingerprint` now folds in a `CHUNK_STRATEGY_VERSION`, and `rqmd embed`'s skip predicate
  is fingerprint-aware: a chunker change (break-point selection, overlap, or AST dispatch) no
  longer leaves the index silently stale. Documents whose vectors carry a superseded fingerprint
  are detected, their old vectors evicted from both `content_vectors` and the HNSW graph, and
  new vectors inserted in their place — `rqmd status`'s `Pending: N` now reflects real
  re-embedding work instead of always reporting 0.

### Added
- `ast-chunking` cargo feature (off by default): tree-sitter-based declaration-boundary chunking
  for TypeScript/TSX/JavaScript/JSX/MJS/CJS/Java/Python, replacing the character-window chunker
  for source files when enabled. Falls back to the existing chunker for unsupported extensions,
  trivial files, or a parse timeout. Feature passthrough added to `rqmd-cli` and `rqmd-mcp` so
  `--features ast-chunking` works from either crate, not just the workspace root.
- `hnsw::remove` — wraps `usearch::Index::remove`, used by the fingerprint-aware embed loop to
  evict superseded vectors without growing the graph.

---

## [0.12.2] - 2026-08-26
### Fixed
- `build-release-notes.sh`: the `--from-existing` extraction branch could abort silently
  (exit 1, no stderr) when the target `## [version]` CHANGELOG section didn't exist yet,
  because its `grep -v` was unguarded against `pipefail` on zero-line input; guarded to match
  the `[Unreleased]` branch.
- `build-release-notes.sh`: the Install/Full-Changelog appendix could no longer be emitted
  against an empty changelog body, preventing a release from ever publishing with
  install-instructions-only notes.
- `release.yml`: the `workflow_dispatch` dry-run path now previews the `[Unreleased]` section
  via the new `--fallback-unreleased` flag when the target version's section doesn't exist yet,
  instead of failing.

---

## [0.12.1] - 2026-08-25
### Fixed
- CI: `rustsec/audit-check` was pinned to `v2.0.0`, whose `action.yml` still
  declares the deprecated `node20` runtime; no tag past `v2.0.0` carries the
  upstream Node 24 fix, so `security.yml` now SHA-pins `rustsec/audit-check` to
  the `main` commit that ships it.
- CI: the release workflow's "Import GPG key" step failed opaquely
  (`gpg: no valid OpenPGP data found`) whenever `GPG_PRIVATE_KEY` was stored
  base64-wrapped instead of raw ASCII-armored — silently blocking every
  release since v0.11.0. The step now auto-detects and unwraps a
  base64-wrapped key, and fails with a non-leaking shape diagnostic
  (byte lengths only) instead of a bare gpg error when the secret is neither.
- CI: `release.yml` declared a top-level `workflows: write` permission, which
  is not a valid `GITHUB_TOKEN` permission scope — GitHub rejected the entire
  workflow file at startup, failing every release in 0 s with zero jobs run
  (this is what actually blocked v0.12.1). The release job now mints a
  short-lived GitHub App installation token and uses it for `actions/checkout`
  and the tag push instead; the App's Workflows permission is what lets the
  push succeed against a commit whose tree touches `.github/workflows/*`,
  which is what blocked the v0.11.1/v0.12.0 tag pushes.
- CI: `release.yml` now also accepts a `workflow_dispatch` trigger
  (`label`/`pr_number`/`dry_run` inputs) as a break-glass path for cutting a
  release without a qualifying PR merge, still routed through the same
  App-token identity rather than a local machine.
- CI: `security.yml`'s `cargo-audit` job now grants `checks: write` — without
  it, `rustsec/audit-check` found 0 vulnerabilities but still failed the job
  because it couldn't publish its result as a check run.

---

## [0.12.0] - 2026-08-25
### Breaking
- `rust-version = "1.88"` is now declared in `[workspace.package]`, inherited
  by all four crates. This is the true floor of the resolved dependency graph
  (`time` 0.3.51, `darling` 0.23, `cookie_store` 0.22), not a new
  requirement — but it is now enforced: a toolchain below 1.88 fails to
  compile with a clear resolver error instead of a confusing one. Anyone
  building rqmd on an older Rust must upgrade to 1.88+.

### Changed
- Migrated all four crates to Rust edition 2024 (needs only 1.85, below the
  1.88 floor, so it costs nothing in compatibility). `unsafe extern "C"`
  blocks and the `std::env::set_var`/`remove_var` call sites edition 2024
  requires as `unsafe` now carry safety comments proving soundness (no
  concurrent env access, or `#[serial]`-guarded tests).
- CI: `rust.yml`'s `build-linux` job now runs a `["stable", "1.88"]`
  toolchain matrix. The pinned `1.88` leg is `continue-on-error` so it can't
  block `dist-binary`, but a real MSRV regression still shows red in PR
  checks.
- Docs: `docs/INSTALL.md` no longer claims a false "≥1.78" floor (was wrong
  by 10 releases); `CONTRIBUTING.md` gained an MSRV policy section;
  `flake.nix` now notes the drift risk of its unpinned
  `nixpkgs-unstable` rustc/cargo.

---

## [0.11.1] - 2026-08-25
### Fixed
- MCP daemon (`rqmd mcp --daemon`) served permanently stale search results
  after any subsequent `rqmd index`/`update`: it opened both the FTS
  (Tantivy `ReloadPolicy::Manual`) and vector (`usearch` mmap `view()`)
  indexes read-only and never reloaded them. `Store` now stats Tantivy's
  `meta.json` (rewritten atomically on every commit — the SQLite main
  file's mtime does not change under WAL-mode writes) and the HNSW file,
  and reloads both when either has advanced.
- `FtsIndex::search_fts_multi` panicked on `limit: 0` (`TopDocs::with_limit`
  asserts `limit != 0`), which — reached via the MCP `search` tool or the
  CLI's `search -n 0` — unwound through the daemon's `Mutex<Store>` guard,
  poisoning it and wedging every subsequent tool call until restart. Zero
  results is now returned directly instead of reaching Tantivy.
- `db::find_documents_by_needles` (`multi_get`'s literal-fragment path)
  built its `LIKE` clauses without escaping `%`/`_`, so a needle containing
  either widened into an unintended wildcard match (e.g. a bare `%`
  matched every document, since every row's `collection/path` contains a
  `/`). Both `LIKE` arms now escape the needle and add `ESCAPE '\'`.
- `resolve_multi_get` classified only `*` as a glob metacharacter, so
  `globset`-valid patterns using `?` or `[a-z]` fell through to the
  literal-needle branch and silently matched the wrong documents (or none).
  Classification now checks for any of `*`, `?`, `[`, `{`.
- An unmatched `#docid`, needle, or glob entry in a `multi_get` pattern was
  silently dropped from the result set with no signal, indistinguishable
  from "the document has no content." Each now emits a `tracing::warn!`.
- CI had no RUSTSEC advisory scan of `Cargo.lock` — the only scanner
  (Trivy) ignores unfixed advisories and only blocks on `CRITICAL`, so a
  patchable `HIGH` Rust advisory would merge unnoticed. Added a
  `cargo-audit` job, and bumped two transitive deps it flagged on first
  run: `crossbeam-epoch` 0.9.18 → 0.9.20 (RUSTSEC-2026-0204, invalid
  pointer deref) and `h2` 0.4.15 → 0.4.16 (RUSTSEC-2026-0258, unbounded
  empty DATA frames).
- CI: a release that failed after tagging (e.g. the v1.0.0 bump-label
  escalation bug) silently skipped asset uploads, release-notes
  finalization, and the Homebrew tap sync, with no supported way to finish
  the job — this is what left v0.11.0 published without a Linux asset and
  the tap pinned to v0.10.6. `upload-assets`, `finalize-notes`, and
  `sync-homebrew` are now a separate reusable workflow
  (`publish-assets.yml`) that also accepts `workflow_dispatch`, so a
  half-finished release can be completed for an already-existing tag.
- `scripts/stamp-changelog-refs.sh`: a release whose commit range contained
  only `chore(release):` commits (e.g. a squash-merged release PR) aborted
  the entire release job instead of falling back to the unfiltered commit
  pool; a genuinely empty range now warns and exits 0 instead of failing
  the release.

---

## [0.11.0] - 2026-08-10
### Breaking
- Every environment variable's doubled-R `RRQMD_` prefix is renamed to the
  single-R `RQMD_`, matching the binary, crates, and URI scheme. No
  compatibility shim — set the new names before upgrading. See
  [docs/MIGRATING.md](docs/MIGRATING.md#migrating-from-rqmd--010x) for the
  full old → new table:

  | Old | New |
  |---|---|
  | `RRQMD_INDEX_DIR` | `RQMD_INDEX_DIR` |
  | `RRQMD_INFERENCE_BACKEND` | `RQMD_INFERENCE_BACKEND` |
  | `RRQMD_ORT_EP` | `RQMD_ORT_EP` |
  | `RRQMD_FORCE_CPU` | `RQMD_FORCE_CPU` |
  | `RRQMD_MCP_HOST` | `RQMD_MCP_HOST` |
  | `RRQMD_MCP_PORT` | `RQMD_MCP_PORT` |
  | `RRQMD_MCP_ALLOW_NON_LOOPBACK` | `RQMD_MCP_ALLOW_NON_LOOPBACK` |
  | `RRQMD_MODEL_IDLE_TTL` | `RQMD_MODEL_IDLE_TTL` |
  | `RRQMD_NO_EXPAND` | `RQMD_NO_EXPAND` |
  | `RRQMD_VERBOSE` | `RQMD_VERBOSE` |

### Fixed
- `rqmd mcp`'s five tools (`query`, `search`, `get`, `multi_get`, `status`)
  reported backend and store errors as successful results with an
  error-shaped string body, so an MCP client could not distinguish a failed
  search from a successful one whose top result happened to discuss errors.
  They now return a real MCP error response on failure.
- `rqmd context add <bare-name>` wrote a key
  (`context:<name>`) that no reader ever looks up — only the fully-qualified
  `context:rqmd://<collection>/` form round-trips — so context silently never
  applied to bare-name adds. `add`/`rm` now resolve a bare name against the
  known collection list and normalize it, or reject with the correct form.
- Collection-scoped BM25 search (`search_fts_multi`) applied its
  collection filter *after* the Tantivy top-K cut, so a scoped query could
  return fewer than the requested limit even when enough in-scope matches
  existed further down the ranking. Candidates are now over-fetched before
  the post-filter so the requested limit is honored.

### Changed
- `rqmd multi-get` (and MCP `multi_get`) glob matching moved from a
  hand-rolled `*`-only matcher to `globset`. Cross-`/` matching is preserved
  (`docs/*` still matches `docs/a/b.md`), and `?`, `[...]`, and `{...}` are
  now supported. An invalid glob pattern is now a reported error instead of
  silently matching nothing.
- `db::purge_collection` and `db::deactivate_missing_documents` now issue
  batched/set-based SQL instead of one query per row, removing two N+1
  patterns from `rqmd update`.
- Search result construction (`Store`'s `search_fts`, `search_vec`,
  `hybrid_query`, `hybrid_query_multi`) now shares one `result_from_doc`/
  `first_chunk` path instead of four near-identical copies, and stops
  running the full multi-pass chunker just to take its first chunk.

### Removed
- The dead `RQMD_CI` CI-only environment variable (set in
  `rust.yml`, read by nothing).
- Verified-unreachable code from `rqmd-core::chunking` (an unreachable
  branch in `extract_snippet`, three unused `build_snippet_result`
  parameters, the ignored `intent` parameter, and the dead `BreakPattern.kind`
  field) and dead ANSI-color helpers from `rqmd-cli::format`.

### Internal
- `crates/rqmd-core/tests/integration.rs` (40 tests) now actually runs in
  CI on both the macOS and Linux legs — CI previously compiled it
  (`--all-targets`) but never executed it (`cargo test --workspace --lib`).
- All `cargo build`/`test`/`clippy`/`run` invocations in CI now pass
  `--locked`.
- Added `[workspace.lints.clippy] all = "deny"` so a local `cargo clippy`
  matches CI's strictness instead of being laxer.
- New tests for `rqmd-cli::format`, `rqmd-cli::commands::context`, and
  `rqmd-cli::store`, previously untested.
- `docs/CRATE-API.md`'s example code is now backed by real doctests on
  `Store` and `InferenceBackend` (`cargo test --doc`), so a future signature
  change fails the build instead of letting the docs drift silently.

---

## [0.10.6] - 2026-08-04
### Fixed
- `rqmd-llm`: model downloads could fail with a 401 even on public repos, and
  a cache populated before revision pinning existed forced a network round
  trip on every run — cache lookups now fall back to the legacy
  `snapshots/<revision>/<file>` layout (verifying the hash once and healing
  `refs/<revision>` so `doctor` and later runs see it directly), a rejected
  credentialed request now retries anonymously instead of hard-failing, and
  `HF_TOKEN`/`HUGGING_FACE_HUB_TOKEN` are now honored ahead of the cached
  token file. `HF_HUB_OFFLINE`, previously documented but not implemented by
  the underlying `hf-hub` crate, now actually disables downloads.

---

## [0.10.5] - 2026-08-03
### Fixed
- `highlight_terms` computed match offsets against a lowercased copy of the
  search result but sliced the original string with them — characters whose
  byte length changes under case folding (e.g. Turkish `İ`, Kelvin sign `K`)
  could shift the slice off a char boundary and panic, or silently highlight
  the wrong span.
- Collection-context truncation in `index.rs` byte-sliced at a fixed offset
  using a byte-length guard that looked like a char-count guard, causing the
  same class of panic on multi-byte UTF-8 input.

---

## [0.10.4] - 2026-08-03
### Fixed
- `rqmd mcp` bypassed the backend factory and hardcoded the llama.cpp
  backend directly, so `RRQMD_INFERENCE_BACKEND=ort` worked for the CLI but
  was silently ignored by the MCP server — both now share one construction
  path (`create_backend`).
- The stale-embeddings check compared against a hardcoded llama.cpp default
  fingerprint regardless of which backend actually produced the vectors,
  causing a permanent false "embeddings are stale" warning whenever a
  non-default backend (e.g. ORT) was active.
- Backends that don't support rerank/generate (e.g. ORT) had their errors
  silently discarded via `.ok()`, degrading `query` to BM25+vector-only with
  no user-visible signal. Callers now check `InferenceBackend::capabilities()`
  and log a warning before skipping an unsupported step.
- `OrtBackend::new()` unconditionally spawned a fresh Tokio runtime to
  download its model via hf-hub, which panics ("Cannot start a runtime from
  within a runtime") when called from an already-async context — exactly
  the situation the MCP-backend-selection fix above now creates the first
  time `rqmd mcp --http` actually reaches this backend. Fixed by mirroring
  `LlamaCppBackend::new()`'s existing `Handle::try_current()` +
  `block_in_place` pattern.

---

## [0.10.3] - 2026-08-03
### Fixed
- Several user-facing strings (status/doctor output, error messages, help
  text, query-syntax doc comments) still referred to `qmd`, the project
  this was ported from, instead of `rqmd`. Notably, `init --help` described
  the directory it creates as `.qmd index` when the command actually
  creates `.rqmd/` — a genuine correctness bug in the help text, not just
  cosmetic drift.
### Documentation
- `BENCHMARK.md` corrected to reference the actual crate name (`rqmd_llm`),
  cache path (`~/.cache/rqmd/`), and index file (`.rqmd/index.sqlite`) used
  by this project, and to stop misattributing an ORT/CoreML noise message
  as a "qmd issue" when it's about this project's own code.

---

## [0.10.2] - 2026-08-03
### Fixed
- `update-homebrew-formula.sh` no longer overwrites its own template when
  rendering the formula, which previously destroyed the `RQMD_*` placeholders
  and caused a second run to silently ship stale version/SHA values.
- `build-release-notes.sh` no longer aborts under `set -Eeuo pipefail` when
  `## [Unreleased]` is empty, which is the expected steady state between
  releases.
- `stamp-changelog-refs.sh` no longer crashes with `unbound variable` under
  bash 3.2 (macOS's default `/bin/bash`) when a commit range contains zero
  commits.

---

## [0.10.1] - 2026-08-03
### Fixed
- `rqmd mcp` no longer leaves an orphaned daemon child process running when
  the parent's health-check times out (e.g. while a large model is still
  loading) — the child is now killed and reaped instead of abandoned.
- Pidfile ownership is now single-writer (the daemon process itself, once
  its listener is bound) instead of being written by both the parent and
  child, closing a race that could leave a stale or missing pidfile.

---

## [0.10.0] - 2026-08-03
### Security
- GGUF model downloads (`rqmd-llm`) now pin an explicit revision per model
  repo and verify the downloaded file's SHA-256 against a known-good hash
  before first use, closing a gap where in-transit tampering, a
  compromised mirror, or a corrupted download could silently swap in a
  different model with no verification. Verification runs on a fresh
  download only (trust-on-first-use), not on every cache hit.
- `HF_ENDPOINT` is now validated to require `https://`; a non-HTTPS or
  malformed value is rejected with an error instead of silently allowing
  model downloads to be redirected over an unencrypted or unexpected
  transport. The download path was also switched to a client that
  actually reads `HF_ENDPOINT`/`HF_HOME` (the previous one silently
  ignored both), so this check now has real effect and cache-directory
  reporting stays consistent with where models are actually downloaded.
- Third-party GitHub Actions (`dtolnay/rust-toolchain`, `Swatinem/rust-cache`,
  `cachix/install-nix-action`, `aquasecurity/trivy-action`) and
  GitHub-authored actions (`actions/checkout`, `actions/upload-artifact`,
  `actions/create-github-app-token`, `github/codeql-action/upload-sarif`)
  are now pinned to a full commit SHA (version tag kept as a trailing
  comment) instead of a mutable tag, closing a gap where a compromised or
  re-tagged upstream release could substitute malicious action code —
  most notably in `upload-assets`, which holds `contents: write` and a
  `GH_TOKEN`.
- `release.yml` checkouts that don't push back to the repository
  (`upload-assets`, `finalize-notes`, `sync-homebrew`) now set
  `persist-credentials: false`, matching the other workflows; the
  `release` job's own checkout keeps the default since it performs the
  actual `git push` of the release tag.
- `release.yml` no longer degrades to publishing an unsigned release tag
  when GPG signing isn't configured or fails — it now fails the job with
  an explicit error instead of a warning.
- Escaped `%`/`_` LIKE metacharacters (and the escape character itself)
  in the docid-prefix lookup (`rqmd-core::db::get_document_by_docid_prefix`),
  fixing non-deterministic document resolution for docids containing
  those characters. Not an injection risk (the query was already
  parameterized) — this was a match-semantics correctness bug.

---

## [0.9.0] - 2026-08-03
### Added
- MCP server now enforces an `Origin` allowlist (previously unset, which
  disabled the underlying library's Origin validation entirely), a request
  body size cap, and a hard cap on `multi_get` result counts.
### Changed
- `/health` now sits behind the same Host-header validation as `/mcp` and no
  longer leaks the daemon PID or index path in its response.
- Binding the MCP server to a non-loopback host now requires an explicit
  opt-in instead of a stderr warning plus automatic self-authorization.

---

## [0.8.1] - 2026-08-02
### Fixed
- `release.yml`: every future release body now gets commit/PR provenance
  stamped in — previously `stamp-changelog-refs.sh` was only ever invoked as a
  one-time manual backfill and was never wired into the pipeline itself.

---

## [0.8.0] - 2026-08-01
### Fixed
- `-c`/`--collection` on `query`, `search`, `vsearch`, and `multi-get` was
  declared as a single-valued flag even though it was documented as
  repeatable and OR-matched across collections. Passing `-c a -c b`
  silently kept only the last value (`b`) and dropped `a` — no error, no
  warning, just a narrower result set than requested. The flag is now
  genuinely repeatable, wired through the existing multi-collection
  plumbing already used by the MCP server. ([`989a8a0`](https://github.com/tylern91/rqmd/commit/989a8a0)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#34](https://github.com/tylern91/rqmd/pull/34)

### Documentation
- `README.md` and `docs/SYNTAX.md` brought up to date with the v0.7.0 CLI
  surface: `similar`, `mcp status`/`stop`, `--rebuild`, `--mask`/`--hidden`,
  `--host`, `--no-expand`, and the real four-counter `update` summary;
  `--format` expanded to all six values; the rerank candidate-pool cap
  explained; the "hidden files always skipped" claim corrected; a Quick
  Start example fixed (missing trailing slash on `context add`); an MCP
  `--host` security warning and tool-parameters reference added; three new
  sections (Score interpretation, How it works + smart chunking, Model
  configuration); `docs/SYNTAX.md` rebranded from `qmd` to `rqmd` and
  corrected on tokenization (exact-token match, not prefix; OR-combined
  multi-term queries). ([`4cdba13`](https://github.com/tylern91/rqmd/commit/4cdba13)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#35](https://github.com/tylern91/rqmd/pull/35)

---

## [0.7.0] - 2026-08-01
### Added
- `rqmd similar <path|#docid>` finds documents most similar to an
  already-indexed one, reusing the existing HNSW index directly — no
  model load required. ([`d34f58c`](https://github.com/tylern91/rqmd/commit/d34f58c)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#33](https://github.com/tylern91/rqmd/pull/33)

### Changed
- `--format` is now a validated enum instead of a bare string: an
  unsupported value (e.g. a typo, or a format a given command doesn't
  support like `get --format md`) now fails fast instead of silently
  falling back to human-readable CLI rendering. ([`d34f58c`](https://github.com/tylern91/rqmd/commit/d34f58c)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#33](https://github.com/tylern91/rqmd/pull/33)
- `--format files` now emits real, absolute filesystem paths (collection
  root joined with the relative path), one per line, instead of the old
  synthetic `#docid,score,file` shape — the old output wasn't a real
  path and couldn't be piped to `xargs`/`cat`. Scripts parsing the old
  `files` shape need to switch to plain path handling. ([`d34f58c`](https://github.com/tylern91/rqmd/commit/d34f58c)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#33](https://github.com/tylern91/rqmd/pull/33)

### Fixed
- Fixed stale single-R `RQMD_*` env var names in `rqmd-cli/src/store.rs`
  doc comments and a stale `vectors.usearch` path in the README; the var
  actually read is `RRQMD_INDEX_DIR`/`RRQMD_INFERENCE_BACKEND` and the
  on-disk file is `hnsw.usearch`. ([`d34f58c`](https://github.com/tylern91/rqmd/commit/d34f58c)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#33](https://github.com/tylern91/rqmd/pull/33)

---

## [0.6.5] - 2026-08-01
### Fixed
- `mcp --daemon` on a port that's already occupied used to print "started"
  and exit 0 even though the child died immediately, because the child's
  stderr went to `/dev/null` and the parent never checked whether the
  server actually came up. The daemon now writes a pidfile, and the parent
  pre-checks the port, waits for the daemon's `/health` endpoint after
  spawning, and on failure surfaces the real log tail and exits non-zero
  instead of reporting false success. ([`4aa9227`](https://github.com/tylern91/rqmd/commit/4aa9227)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#32](https://github.com/tylern91/rqmd/pull/32)
- Added `mcp stop`/`mcp status`, backed by the same pidfile. Identity is
  confirmed by cross-checking the recorded pid against the daemon's own
  `/health` response (never a bare pid match, since pids get recycled),
  so `stop`/`status` never signal an unrelated process and a stale
  pidfile never blocks a fresh start. ([`4aa9227`](https://github.com/tylern91/rqmd/commit/4aa9227)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#32](https://github.com/tylern91/rqmd/pull/32)
- The daemon now shuts down gracefully on SIGTERM/ctrl-c instead of
  needing to be killed as an orphan, logs to a real file instead of
  `/dev/null`, and `--daemon` now implies `--http` instead of conflicting
  with it. `--host`/`RRQMD_MCP_HOST` is supported for non-loopback binds,
  with a loud warning naming what's exposed (unauthenticated full-text
  and semantic search, plus arbitrary file content via `get`). ([`4aa9227`](https://github.com/tylern91/rqmd/commit/4aa9227)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#32](https://github.com/tylern91/rqmd/pull/32)
- Docs: removed the `SYNTAX.md` MCP `searches` array and REST `/query`
  endpoint, neither of which exist — the `query`/`search` MCP tools take
  the same `query` string as the CLI, served over the MCP protocol
  itself (stdio or `/mcp`), with `/health` as the only bespoke REST
  endpoint. Also removed the dead `RRQMD_CI`/`QMD_CI` README rows —
  nothing in the codebase reads that variable. ([`4aa9227`](https://github.com/tylern91/rqmd/commit/4aa9227)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#32](https://github.com/tylern91/rqmd/pull/32)

---

## [0.6.4] - 2026-08-01
### Fixed
- `embed_fingerprint` (used to detect a stale vector index) was derived
  from hardcoded literals that happened to match the chunking constants
  at one point in time, so a chunking change was permanently
  undetectable. It's now derived from the actual chunking constants. ([`6edfc27`](https://github.com/tylern91/rqmd/commit/6edfc27)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#31](https://github.com/tylern91/rqmd/pull/31)
- Embedding now applies the model's documented query/passage prompt
  asymmetry instead of embedding queries and document chunks
  identically; HyDE's hypothetical-document text is embedded on the
  passage side, since that's the subspace it needs to land in to work. ([`6edfc27`](https://github.com/tylern91/rqmd/commit/6edfc27)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#31](https://github.com/tylern91/rqmd/pull/31)
- The llama.cpp backend now L2-normalizes its embedding output, matching
  the documented contract and the ONNX Runtime backend's existing
  behavior (previously the two backends silently disagreed). Cosine
  similarity is scale-invariant, so result ordering is unaffected. ([`6edfc27`](https://github.com/tylern91/rqmd/commit/6edfc27)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#31](https://github.com/tylern91/rqmd/pull/31)
- `doctor`, `embed` (without `--rebuild`), `query`, and `vsearch` now
  share one stale-fingerprint check that warns instead of silently
  degrading or auto-rebuilding, and correctly flags a single uniformly
  stale index — not just a mix of fingerprints. ([`6edfc27`](https://github.com/tylern91/rqmd/commit/6edfc27)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#31](https://github.com/tylern91/rqmd/pull/31)
- Fixed stale single-R `RQMD_*` env var names in `rqmd-llm` doc
  comments; the vars actually read are `RRQMD_INFERENCE_BACKEND`,
  `RRQMD_ORT_EP`, and `RRQMD_FORCE_CPU`. ([`6edfc27`](https://github.com/tylern91/rqmd/commit/6edfc27)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#31](https://github.com/tylern91/rqmd/pull/31)

**Note:** every fix above shifts the embedding fingerprint, so upgrading
triggers one re-embed (`rqmd embed --rebuild`) rather than three
separate ones across future releases.

---

## [0.6.3] - 2026-08-01
### Fixed
- `update` no longer reports a hardcoded "0 removed": it now diffs the
  indexed set against the real walked file list per collection and
  soft-deletes (`active = 0`) documents whose file was deleted or renamed
  away, sweeping the matching Tantivy entries so they stop being
  searchable immediately. Previously a rename permanently doubled that
  document in search results, and a deleted file kept being returned with
  a path that no longer existed. ([`8383dfc`](https://github.com/tylern91/rqmd/commit/8383dfc)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#30](https://github.com/tylern91/rqmd/pull/30)
- `collection remove` no longer leaves every document, its content,
  vectors, and search-index entries fully searchable after the collection
  is supposedly gone — it now purges everything it owns (content/vectors
  no longer referenced by any other collection are dropped too, since
  content is deduplicated globally by hash). ([`8383dfc`](https://github.com/tylern91/rqmd/commit/8383dfc)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#30](https://github.com/tylern91/rqmd/pull/30)
- Re-indexing an existing path could silently feed a stale/unrelated
  document id into the search index (SQLite doesn't advance
  `last_insert_rowid()` on an upsert's `ON CONFLICT DO UPDATE` arm); fixed
  by reading the id back with `RETURNING id`. ([`8383dfc`](https://github.com/tylern91/rqmd/commit/8383dfc)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#30](https://github.com/tylern91/rqmd/pull/30)

---

## [0.6.2] - 2026-08-01
### Fixed
- Collection scoping (`-c <collection>`) no longer returns false-empty when
  the target collection is a small minority of a larger corpus: BM25 now
  pushes a must-clause down onto the indexed `filepath` field to narrow the
  candidate pool before the existing exact-prefix post-filter, and vector
  search widens its candidate count until enough in-scope hits are found. ([`5a2e158`](https://github.com/tylern91/rqmd/commit/5a2e158)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#29](https://github.com/tylern91/rqmd/pull/29)
- `vsearch`/hybrid search no longer return the same document once per chunk:
  both vector search and RRF fusion now dedupe to the best-scoring chunk per
  document. This also removes RRF's systematic bias toward long documents,
  which previously accumulated a rank-based score once per chunk.
  `-n`/`--limit` is no longer silently capped at 20 — the internal rerank
  candidate pool now scales with the requested limit
  (`clamp(limit*2, RERANK_CANDIDATE_LIMIT, 100)`), warning when it's capped. ([`5a2e158`](https://github.com/tylern91/rqmd/commit/5a2e158)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#29](https://github.com/tylern91/rqmd/pull/29)
- A query containing FTS special syntax (e.g. a colon read as a field
  specifier) no longer degrades to a silent empty result — parsing is now
  lenient, with a warning logged on partial parse failures. ([`5a2e158`](https://github.com/tylern91/rqmd/commit/5a2e158)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#29](https://github.com/tylern91/rqmd/pull/29)
- `collection exclude` (`include_by_default = 0`) is no longer a no-op:
  default-scope queries now resolve the included-collection set once per
  query and skip scoping entirely when every collection is included. ([`5a2e158`](https://github.com/tylern91/rqmd/commit/5a2e158)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#29](https://github.com/tylern91/rqmd/pull/29)

---

## [0.6.1] - 2026-08-01
### Fixed
- `collection add`/`index update` no longer report success while indexing
  zero files: a collection root under a dot-directory (e.g. a dotfiles
  checkout) is now resolved relative to the collection root before the
  exclusion scan, instead of matching dot-components in the absolute path.
  Dot-directories nested inside the tree are still excluded by default; pass
  `--hidden` to include them. ([`ae75815`](https://github.com/tylern91/rqmd/commit/ae75815)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#28](https://github.com/tylern91/rqmd/pull/28)
- Frontmatter is now parsed: every note used to be titled `"---"` because the
  YAML fence was indexed verbatim. Title now resolves from frontmatter
  `title:` → first `#` heading → filename stem, the fence is stripped from
  indexed/searched text, and `tags:`/`aliases:` values are folded in as extra
  search terms. Content hashing runs over the stripped text, so a
  metadata-only frontmatter edit no longer forces a full re-embed. ([`ae75815`](https://github.com/tylern91/rqmd/commit/ae75815)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#28](https://github.com/tylern91/rqmd/pull/28)
- Multi-glob collection masks (`**/*.{md,mdx,txt}`, comma-separated patterns)
  used to match zero or only some files, and `collection add` vs.
  `index update` could silently disagree on membership. Both now share one
  glob-set builder that errors loudly on a malformed pattern instead of
  matching nothing. ([`ae75815`](https://github.com/tylern91/rqmd/commit/ae75815)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#28](https://github.com/tylern91/rqmd/pull/28)
- Unreadable files were previously skipped with no count; the indexing
  summary now reports skips by reason (not UTF-8, permission denied, I/O
  error). `collection add <file>` on a non-directory path now fails instead
  of persisting a document with an empty relative path. ([`ae75815`](https://github.com/tylern91/rqmd/commit/ae75815)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#28](https://github.com/tylern91/rqmd/pull/28)
- README: corrected the documented index-storage path — `dirs::cache_dir()`
  resolves to `~/Library/Caches/rqmd/` on macOS, not `~/.cache/rqmd/`. ([`ae75815`](https://github.com/tylern91/rqmd/commit/ae75815)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#28](https://github.com/tylern91/rqmd/pull/28)

### Removed
- `example-index.yml`, a stale artifact demonstrating the now-fixed
  multi-extension glob bug. ([`ae75815`](https://github.com/tylern91/rqmd/commit/ae75815)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#28](https://github.com/tylern91/rqmd/pull/28)

---

## [0.6.0] - 2026-07-31
### Added
- Each GGUF model (embed, rerank, generate) now loads lazily on first use
  instead of all three loading unconditionally in `LlamaCppBackend::new`.
  `status` and `doctor` remain load-free. ([`4958377`](https://github.com/tylern91/rqmd/commit/4958377)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#26](https://github.com/tylern91/rqmd/pull/26)
- Idle model eviction: `RRQMD_MODEL_IDLE_TTL` (default 300s, `0` disables)
  controls how long a loaded model may sit unused before a periodic sweep
  releases it. Without this, query expansion being on by default meant the
  ~2 GB generate model would load within a few queries and never be freed,
  ratcheting a long-lived daemon's RSS upward (measured at 2.97 GB on a
  6-day-old daemon that should idle around 750 MB). ([`4958377`](https://github.com/tylern91/rqmd/commit/4958377)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#26](https://github.com/tylern91/rqmd/pull/26)

### Fixed
- Corrected two places that claimed `rerank_n_ctx` defaults to 512 (module
  doc in `rqmd-llm`, `BENCHMARK.md`) — the shipped default is 2048; 512 is a
  documented tuning option for the 448 MiB KV budget on Apple Silicon, not
  the default. ([`4958377`](https://github.com/tylern91/rqmd/commit/4958377)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#26](https://github.com/tylern91/rqmd/pull/26)

---

## [0.5.2] - 2026-07-30
### Changed
- The HNSW vector index is now memory-mapped (`VectorIndex::view`) instead of
  fully read into RAM (`VectorIndex::load`) for every read-only code path —
  `rqmd-mcp`, `query`, `search`, `get`, `multi_get`, `status`, `ls`, `context`,
  and the query-latency benchmark. This moves the on-disk index's private RSS
  cost (~685 MB uncompressed F32) into shared, evictable page cache. Indexing
  paths (`embed`, `update`, `collection add`, `init`) still open the store
  read-write and load the index fully, since usearch has no documented
  mutate-after-view behavior. A `Store` opened read-only now returns a clean
  error instead of attempting a write if a mutating code path is reached. ([`d34feac`](https://github.com/tylern91/rqmd/commit/d34feac)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#25](https://github.com/tylern91/rqmd/pull/25)

---

## [0.5.1] - 2026-07-26
### Fixed
- Query-time context resolution only ever considered the collection-root
  context (`context:rqmd://<collection>/`) and the legacy global context
  (`context:/`) — `get_context_for_collection` never received a document's
  path, so any per-subdirectory context added via `rqmd context add
  "rqmd://<collection>/<subpath>/" ...` was stored and listed but structurally
  unreachable at query time. Added `get_context_for_path(conn, collection,
  rel_path)`, which walks a matched document's path from its deepest ancestor
  directory up to the collection root, returning the first configured context
  found (falling back to the root/legacy behavior if no ancestor matches).
  Wired into all three query-result-building call sites (vector search,
  hybrid+rerank, and BM25) so results now carry the nearest curated context
  for their area instead of only ever the collection-wide one. Ancestor
  lookups match a document's stored path verbatim (no case-folding or
  slugification), so context keys must be added using the same casing as
  `rqmd ls`/`documents.path`. ([`2894af4`](https://github.com/tylern91/rqmd/commit/2894af4)) by [@tylern91](https://github.com/tylern91) in [#23](https://github.com/tylern91/rqmd/pull/23)

---

## [0.5.0] - 2026-07-13
### Fixed
- `multi-get` (CLI and MCP) matched plain path fragments with an unanchored substring
  check, so a pattern like `README.md` could silently also return `OLD-README.md` —
  worst case for a caller that expects one document and gets the wrong one with no
  error. Matching is now anchored at a `/` path-segment boundary; an explicit glob
  (e.g. `docs/*.md`) is required for fragment/prefix matching, matching the MCP
  tool's documented behavior. ([`6d6bf58`](https://github.com/tylern91/rqmd/commit/6d6bf58)) by [@tylern91](https://github.com/tylern91) in [#22](https://github.com/tylern91/rqmd/pull/22)
- `#docid` prefix lookups (`get_document_by_docid_prefix`) had no deterministic
  tie-break on a hash-prefix collision (`LIMIT 1` with no `ORDER BY`), so the
  resolved document could vary run to run. Now ordered by `(collection, path)`
  before `LIMIT 1`. ([`6d6bf58`](https://github.com/tylern91/rqmd/commit/6d6bf58)) by [@tylern91](https://github.com/tylern91) in [#22](https://github.com/tylern91/rqmd/pull/22)

### Added
- `--no-expand` flag (`RRQMD_NO_EXPAND` env) on `rqmd query`, and an `expand: false`
  input on the MCP `query` tool, to skip the LLM query-expansion/HyDE round-trip.
  BM25 + vector retrieval and RRF fusion still run — this is pure hybrid retrieval
  without the extra generation call, for corpora or callers that don't need it. ([`6d6bf58`](https://github.com/tylern91/rqmd/commit/6d6bf58)) by [@tylern91](https://github.com/tylern91) in [#22](https://github.com/tylern91/rqmd/pull/22)

### Changed
- `multi-get`'s plain-pattern resolution now pushes down to SQL
  (`find_documents_by_needles`) instead of loading every document in the index and
  filtering in Rust — avoids a full-table scan for the common explicit-path case. ([`6d6bf58`](https://github.com/tylern91/rqmd/commit/6d6bf58)) by [@tylern91](https://github.com/tylern91) in [#22](https://github.com/tylern91/rqmd/pull/22)
- CLI and MCP `multi-get` now share one resolution implementation
  (`rqmd_core::resolve`), removing a duplicated `glob_match`/matching function that
  had drifted between the two crates. ([`6d6bf58`](https://github.com/tylern91/rqmd/commit/6d6bf58)) by [@tylern91](https://github.com/tylern91) in [#22](https://github.com/tylern91/rqmd/pull/22)

### CI
- `rust.yml`'s `upload-artifact` step bumped from `@v4` to `@v7`. ([`6d6bf58`](https://github.com/tylern91/rqmd/commit/6d6bf58)) by [@tylern91](https://github.com/tylern91) in [#22](https://github.com/tylern91/rqmd/pull/22)

---

## [0.4.2] - 2026-07-13
### Fixed
- The per-collection pre-update hook (`rqmd collection update-cmd`, shown as
  `Hook:` in `collection show`) was persisted, loaded, and displayed but never
  executed — `rqmd update` walked and reindexed the collection directory
  without ever running it. `run_update` now spawns the stored command via
  `sh -c` with the collection's directory as CWD before walking it, warning
  (not failing) on a non-zero exit or spawn error. ([`c46dfbb`](https://github.com/tylern91/rqmd/commit/c46dfbb)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#21](https://github.com/tylern91/rqmd/pull/21)

---

## [0.4.1] - 2026-07-08
### Fixed
- `rqmd --version` and the MCP server's `server_info` were pinned at `0.2.0` since
  the v0.3.0 release — every crate `Cargo.toml` still hardcoded the old literal, and
  the release pipeline built binaries from the tagged tree without ever touching it.
  Version is now a single `[workspace.package]` value inherited by every crate
  (`version.workspace = true`), so one line bumps all of them. ([`4e65bbf`](https://github.com/tylern91/rqmd/commit/4e65bbf)) by [@tylern91](https://github.com/tylern91) in [#20](https://github.com/tylern91/rqmd/pull/20)
- Added `scripts/check-version-sync.sh`, wired into CI, which fails the build if the
  workspace version and the CHANGELOG's top release heading disagree — the exact
  drift that caused this bug. ([`4e65bbf`](https://github.com/tylern91/rqmd/commit/4e65bbf)) by [@tylern91](https://github.com/tylern91) in [#20](https://github.com/tylern91/rqmd/pull/20)
- Added a release-time assertion (`upload-assets` job) that the built binary's
  `--version` output matches the tag being released, as a final safety net. ([`4e65bbf`](https://github.com/tylern91/rqmd/commit/4e65bbf)) by [@tylern91](https://github.com/tylern91) in [#20](https://github.com/tylern91/rqmd/pull/20)

---

## [0.4.0] - 2026-07-08
### Added
- `rqmd doctor` now warns when the index contains chunks embedded under more than
  one embedding fingerprint (stale vectors left behind by a model or chunking
  change), listing per-fingerprint chunk counts and recommending `rqmd embed --rebuild`. ([`2f383b5`](https://github.com/tylern91/rqmd/commit/2f383b5)) by [@tylern91](https://github.com/tylern91) in [#19](https://github.com/tylern91/rqmd/pull/19)
- Test coverage for special-character paths (`#`, `&`, spaces, `[]`, `()`) round-tripping
  through index → search → get, and dotted-version (e.g. `2026.4.10`) BM25 tokenization. ([`2f383b5`](https://github.com/tylern91/rqmd/commit/2f383b5)) by [@tylern91](https://github.com/tylern91) in [#19](https://github.com/tylern91/rqmd/pull/19)

### Changed
- **Breaking (MCP):** the `query`, `search`, and `multi_get` MCP tools now take
  `collections: [...]` (an array) instead of `collection` (a single string) — matches
  qmd 2.6.3's multi-collection filter. Existing MCP client configs passing a bare
  string must switch to an array; omitting the field still searches all collections. ([`2f383b5`](https://github.com/tylern91/rqmd/commit/2f383b5)) by [@tylern91](https://github.com/tylern91) in [#19](https://github.com/tylern91/rqmd/pull/19)
- SQLite `busy_timeout` raised from 5s to 30s so a long embed batch no longer wedges
  a concurrent MCP/CLI reader. ([`2f383b5`](https://github.com/tylern91/rqmd/commit/2f383b5)) by [@tylern91](https://github.com/tylern91) in [#19](https://github.com/tylern91/rqmd/pull/19)

### CI
- `security.yml`'s Trivy checkout now pins `fetch-depth: 1` and
  `persist-credentials: false`, matching the other workflow jobs' explicit settings. ([`2f383b5`](https://github.com/tylern91/rqmd/commit/2f383b5)) by [@tylern91](https://github.com/tylern91) in [#19](https://github.com/tylern91/rqmd/pull/19)

---

## [0.3.1] - 2026-07-05

### Fixed
- Release binaries and the Homebrew tap now publish correctly; v0.3.0 shipped
  without assets due to a GitHub immutable-release conflict in the upload pipeline. ([`ea99569`](https://github.com/tylern91/rqmd/commit/ea99569)) by [@tylern91](https://github.com/tylern91) in [#17](https://github.com/tylern91/rqmd/pull/17)

---

## [0.3.0] - 2026-07-05

### Added
- Homebrew tap (`brew tap tylern91/rqmd && brew install rqmd`) — downloads a prebuilt binary; no Rust toolchain or cmake required ([`acbee10`](https://github.com/tylern91/rqmd/commit/acbee10)) by [@tylern91](https://github.com/tylern91) in [#16](https://github.com/tylern91/rqmd/pull/16)
- `cargo install --git https://github.com/tylern91/rqmd --locked rqmd-cli` one-liner install documented in README ([`acbee10`](https://github.com/tylern91/rqmd/commit/acbee10)) by [@tylern91](https://github.com/tylern91) in [#16](https://github.com/tylern91/rqmd/pull/16)
- Prebuilt release binaries (macOS arm64, Linux x86_64) attached to every GitHub Release as `rqmd-<version>-<platform>.tar.gz` with `.sha256` sidecar files ([`acbee10`](https://github.com/tylern91/rqmd/commit/acbee10)) by [@tylern91](https://github.com/tylern91) in [#16](https://github.com/tylern91/rqmd/pull/16)

### Changed
- README Installation section now leads with Homebrew and `cargo install --git`, followed by prebuilt binary download, then the existing from-source path ([`acbee10`](https://github.com/tylern91/rqmd/commit/acbee10)) by [@tylern91](https://github.com/tylern91) in [#16](https://github.com/tylern91/rqmd/pull/16)

### CI
- `release.yml`: new `upload-assets` matrix job builds and attaches platform binaries after each release tag; optional `HOMEBREW_TAP_TOKEN` secret triggers automatic formula sync to `tylern91/homebrew-rqmd` ([`acbee10`](https://github.com/tylern91/rqmd/commit/acbee10)) by [@tylern91](https://github.com/tylern91) in [#16](https://github.com/tylern91/rqmd/pull/16)
- `scripts/update-homebrew-formula.sh`: new script fills sha256 values into `packaging/homebrew/rqmd.rb` and optionally pushes to the tap repo ([`acbee10`](https://github.com/tylern91/rqmd/commit/acbee10)) by [@tylern91](https://github.com/tylern91) in [#16](https://github.com/tylern91/rqmd/pull/16)

---

## [0.2.3] - 2026-07-05

### Added
- Security scanning CI: new `.github/workflows/security.yml` runs Trivy `fs` scan on every
  PR and push to `main`. CRITICAL + HIGH findings are uploaded to the GitHub Security tab
  (code-scanning alerts, SARIF). A second blocking step hard-fails the PR check on any
  CRITICAL vulnerability with a known fix (`ignore-unfixed: true`). HIGH findings are
  recorded but non-blocking. ([`a5ce3d4`](https://github.com/tylern91/rqmd/commit/a5ce3d4)) by [@tylern91](https://github.com/tylern91) in [#15](https://github.com/tylern91/rqmd/pull/15)

### Changed
- Binary assets are now tracked with Git LFS. A `.gitattributes` file declares LFS
  patterns for images (`*.png`, `*.jpg`, `*.gif`, `*.webp`, `*.pdf`), ML model files
  (`*.gguf`, `*.onnx`, `*.bin`), and archives (`*.tar.gz`, `*.zip`). The existing
  `assets/qmd-architecture.png` has been converted to a pointer. New binaries committed
  to the repo will land in LFS automatically. ([`a5ce3d4`](https://github.com/tylern91/rqmd/commit/a5ce3d4)) by [@tylern91](https://github.com/tylern91) in [#15](https://github.com/tylern91/rqmd/pull/15)

---

## [0.2.2] - 2026-07-05

### Fixed
- `rqmd query` (and `search`/`vsearch`) no longer panics with `assertion failed: self.is_char_boundary` when a result snippet contains multi-byte UTF-8 characters near the truncation boundary (#chunking) ([`c20009c`](https://github.com/tylern91/rqmd/commit/c20009c)) by [@tylern91](https://github.com/tylern91) in [#13](https://github.com/tylern91/rqmd/pull/13)

---

## [0.2.1] - 2026-07-04
### Fixed

- `rqmd context check`: falsely reported all collections as MISSING even when
  contexts were correctly set via `rqmd context add`. Root cause was an
  `rrqmd://` (double-r) URI-scheme typo in the lookup key inside `check()`,
  while `context add` stores the canonical single-r `rqmd://` key. Fixed by
  extracting `collection_context_key()` in `db.rs` as the shared key-builder
  used by both `check()` and `get_context_for_collection`, eliminating the
  duplicated literal that allowed the drift. Regression test added. ([`7d1979e`](https://github.com/tylern91/rqmd/commit/7d1979e)) by [@tylern91](https://github.com/tylern91) in [#12](https://github.com/tylern91/rqmd/pull/12)

---

## [0.2.0] - 2026-07-03
### Added

- `rqmd status`: Models section now shows the exact downloaded `.gguf` filename
  alongside the HuggingFace repo URL (e.g. `└─ embeddinggemma-300M-Q8_0.gguf`
  under the repo link). Previously only the repo URL was shown, leaving the actual
  quantization variant opaque to the user. ([`e4c23d0`](https://github.com/tylern91/rqmd/commit/e4c23d0)) by [@tylern91](https://github.com/tylern91) in [#9](https://github.com/tylern91/rqmd/pull/9)

- `rqmd bench`: new in-process query-latency phase. When `--index-dir` points at a
  real index (`index.sqlite` present), the bench opens the store once (amortising
  model load), warms up each mode, then reports **p50/p99 in µs** across all query–
  round combinations for: BM25, vector, hybrid-no-rerank, and hybrid-with-rerank.
  Previously `bench` timed only embedding throughput on a hardcoded 10-text array
  and ignored `index_dir` entirely. Results are now printed per-mode as each
  completes (no batching at the end). ([`e4c23d0`](https://github.com/tylern91/rqmd/commit/e4c23d0)) by [@tylern91](https://github.com/tylern91) in [#9](https://github.com/tylern91/rqmd/pull/9)

- `BENCHMARK.md`: new Full-Corpus Runtime Benchmark section. Runs on a large local
  markdown corpus (≈62.9k documents, 210k vectors, 1.5 GB index) on Apple M-series.
  Records end-to-end indexing rate, in-process embed throughput (Metal GPU and CPU),
  query latency p50/p99 per mode (BM25 / Vec / Hybrid), and search quality Hit@K.
  All numbers are aggregate only — no corpus paths or document content. ([`e4c23d0`](https://github.com/tylern91/rqmd/commit/e4c23d0)) by [@tylern91](https://github.com/tylern91) in [#9](https://github.com/tylern91/rqmd/pull/9)

- `scripts/install.sh`: content-aware install that replaces `cargo install --path`.
  Uses `cargo build` fingerprinting (content-based, not version-based) then atomically
  copies the fresh binary to `~/.cargo/bin/rqmd`. Supports `RQMD_PROFILE` env var and
  passes extra args through (e.g. `./scripts/install.sh --features ort-backend`). ([`3416488`](https://github.com/tylern91/rqmd/commit/3416488)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#8](https://github.com/tylern91/rqmd/pull/8)
- File exclusion on `collection add` and `rqmd update`: new `--ignore <PATTERN>` flag
  accepts gitignore-style glob patterns (powered by `globset`). Built-in exclusions
  always apply: hidden paths (`.`-prefixed), `node_modules`, `vendor`, `dist`, `build`,
  `target`, `.cache`. Patterns are stored in the collection record and re-applied on
  every subsequent `update` run for that collection. ([`3416488`](https://github.com/tylern91/rqmd/commit/3416488)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#8](https://github.com/tylern91/rqmd/pull/8)
- `rqmd mcp --daemon`: self-respawns as a background HTTP process (implies `--http`)
  and exits, leaving the server running detached. Existing `--http`/`--port` flags
  are unchanged. ([`3416488`](https://github.com/tylern91/rqmd/commit/3416488)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#8](https://github.com/tylern91/rqmd/pull/8)
- GPU feature flags in `rqmd-llm` and `rqmd-cli`: `metal` (default on, no behaviour
  change for existing macOS builds), `cuda`, and `vulkan`. CPU-only builds:
  `--no-default-features`. Previously `metal` was hardcoded in the `llama-cpp-2` dep. ([`3416488`](https://github.com/tylern91/rqmd/commit/3416488)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#8](https://github.com/tylern91/rqmd/pull/8)

### Fixed

- cmake 4.x is now supported for building `llama-cpp-sys-2` on macOS. The previous
  belief that cmake 4.x would break the llama.cpp CMake build was Python-specific
  (the Python `cmake` pip package had an incompatibility); the Rust `llama-cpp-2`
  crate builds cleanly with cmake 4.x. The CI `pip install "cmake<4"` pin has been
  removed from `rust.yml` (both `build-macos` and `dist-binary` jobs). The README
  troubleshooting block and `flake.nix` / `nix.yml` comments have been updated
  accordingly. ([`e4c23d0`](https://github.com/tylern91/rqmd/commit/e4c23d0)) by [@tylern91](https://github.com/tylern91) in [#9](https://github.com/tylern91/rqmd/pull/9)

- Environment variable names corrected throughout documentation. All `rqmd` env vars
  use the `RRQMD_` prefix (double-R), matching what the code actually reads. The
  docs previously showed `RQMD_*` (single-R), which silently had no effect. Affected:
  `README.md`, `BENCHMARK.md`, `scripts/crosscheck.sh`. Correct names:
  `RRQMD_INDEX_DIR`, `RRQMD_INFERENCE_BACKEND`, `RRQMD_ORT_EP`, `RRQMD_FORCE_CPU`,
  `RRQMD_CI`, `RRQMD_VERBOSE`. ([`e4c23d0`](https://github.com/tylern91/rqmd/commit/e4c23d0)) by [@tylern91](https://github.com/tylern91) in [#9](https://github.com/tylern91/rqmd/pull/9)

- `rqmd update`: unchanged documents no longer re-added to the Tantivy FTS index.
  Previously `index_document_fts_only` always called `fts.add_document` even when the
  content hash was identical, causing duplicate Tantivy segments that inflated scores
  and grew the on-disk index on every `update` run. ([`3416488`](https://github.com/tylern91/rqmd/commit/3416488)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#8](https://github.com/tylern91/rqmd/pull/8)
- File exclusion: non-UTF-8 path components now correctly exclude the path (fail-closed)
  instead of silently passing all exclusion checks via `unwrap_or("")`. ([`3416488`](https://github.com/tylern91/rqmd/commit/3416488)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#8](https://github.com/tylern91/rqmd/pull/8)

### Changed

- `BENCHMARK.md`: removed "Phase 0" internal-phase framing; fixed stale `QMD_*` env
  vars to `RQMD_*`; removed stale "Phase 6" internal reference. All tables and
  performance comparison data preserved. ([`3416488`](https://github.com/tylern91/rqmd/commit/3416488)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#8](https://github.com/tylern91/rqmd/pull/8)
- `README.md`: six new sections — *Excluding files*, *Models*, *MCP server*, *Where
  data lives*, *Differences from qmd*, *Migrating from qmd*. QMD inspiration credit
  added to tagline and Acknowledgements. Install docs now reference `scripts/install.sh`. ([`3416488`](https://github.com/tylern91/rqmd/commit/3416488)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#8](https://github.com/tylern91/rqmd/pull/8)
- All four `Cargo.toml` files: added `publish = false`, `repository`, `keywords`,
  `categories` metadata. `rqmd` package name is taken on crates.io by a separate
  project (`stn/rqmd`); `publish = false` guards against accidental publish. ([`3416488`](https://github.com/tylern91/rqmd/commit/3416488)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#8](https://github.com/tylern91/rqmd/pull/8)
- Stale `qmd-cli` / `target/dist/qmd` / `QMD_INDEX_DIR` references fixed in
  `.cargo/config.toml`, `flake.nix`, and `scripts/crosscheck.sh`. ([`3416488`](https://github.com/tylern91/rqmd/commit/3416488)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#8](https://github.com/tylern91/rqmd/pull/8)

---

## [0.1.6] - 2026-06-30
### Added

- Phase 4: HyDE / query expansion — generation model (Qwen3-1.7B Q8_0) downloaded
  eagerly alongside embed/rerank; free-form constrained generation with ChatML prompt;
  `lex:`/`vec:`/`hyde:` expansion results fused via RRF (expansion weight 1.0,
  original weight 2.0); non-fatal fallback (warn + original results) on any error. ([`9799131`](https://github.com/tylern91/rqmd/commit/9799131)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#7](https://github.com/tylern91/rqmd/pull/7)
- Typed-line query parser (`rqmd-core::query::parse_query`): routes `lex:`/`vec:`/`hyde:`/`intent:`
  typed-doc mode directly to their respective search methods; plain lines run expansion. ([`9799131`](https://github.com/tylern91/rqmd/commit/9799131)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#7](https://github.com/tylern91/rqmd/pull/7)
- `--intent <STRING>` flag on `rqmd query` and `intent` field in MCP `QueryInput`;
  intent steers the expansion prompt, reranker cross-encoder query, and snippet term
  selection. ([`9799131`](https://github.com/tylern91/rqmd/commit/9799131)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#7](https://github.com/tylern91/rqmd/pull/7)

### Fixed

- Generation model was never downloaded or used: `generate_constrained` was a stub that
  `bail!()`ed on all backends and the expansion step was skipped. ([`9799131`](https://github.com/tylern91/rqmd/commit/9799131)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#7](https://github.com/tylern91/rqmd/pull/7)
- Generation model repo name was wrong (`ggml-org/Qwen3-1.7B-Q8_0-GGUF` does not exist;
  correct: `ggml-org/Qwen3-1.7B-GGUF`) and filename casing was wrong (`qwen3-1.7b-q8_0.gguf`
  → `Qwen3-1.7B-Q8_0.gguf`). ([`9799131`](https://github.com/tylern91/rqmd/commit/9799131)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#7](https://github.com/tylern91/rqmd/pull/7)
- GBNF grammar sampling caused uncatchable process aborts (`GGML_ASSERT(!stacks.empty())`
  via C FFI when a multi-byte token drove the grammar into a dead state); replaced with
  free-form generation (temp/top_k/top_p/dist sampler chain) + lenient line parsing. ([`9799131`](https://github.com/tylern91/rqmd/commit/9799131)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#7](https://github.com/tylern91/rqmd/pull/7)

---

## [0.1.5] - 2026-06-30

### Fixed

- `doctor`: fix model-cache check always reporting "not cached" on macOS. Root
  cause: the check used `dirs::cache_dir()` (→ `~/Library/Caches/huggingface/hub`)
  while hf-hub stores models in `~/.cache/huggingface/hub`. Replaced the manual
  path rebuild with a `rqmd_llm::model_cache_report()` helper that delegates to
  `hf_hub::Cache::from_env()`, so the path matches the actual downloader and
  `HF_HOME` overrides are honoured. ([`73231ca`](https://github.com/tylern91/rqmd/commit/73231ca)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#6](https://github.com/tylern91/rqmd/pull/6)
- `doctor`: add Generation model (`Qwen3-1.7B`) to the model-cache report (it was
  missing; it downloads on first HyDE query expansion, so "not cached" is accurate
  until first use). ([`73231ca`](https://github.com/tylern91/rqmd/commit/73231ca)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#6](https://github.com/tylern91/rqmd/pull/6)

## [0.1.4] - 2026-06-30

### Fixed

- `update`: replace hard-coded 60-column space-pad clear with `\r\x1b[2K` so the
  progress line is fully erased before each collection's `Indexed:` summary,
  regardless of terminal width or path length. ([`1fa9c72`](https://github.com/tylern91/rqmd/commit/1fa9c72)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#5](https://github.com/tylern91/rqmd/pull/5)
- `status`, `embed`, `update`, `doctor`: fix phantom `Pending: N need embedding`
  that `rqmd embed` never cleared. Root cause: the "needs embedding" COUNT query
  was body-blind — it counted empty-body documents (hash = SHA-256 of `""`) as
  pending, but the embed loop skips empty bodies. Centralized the query into
  `db::count_docs_needing_embed` with a `JOIN content … AND length(c.doc) > 0`
  filter so the count matches what embed will actually process. ([`1fa9c72`](https://github.com/tylern91/rqmd/commit/1fa9c72)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#5](https://github.com/tylern91/rqmd/pull/5)

## [0.1.3] - 2026-06-29

### Fixed

- `update`: show real file total in progress (`Indexing: N/total`) by pre-collecting
  matching paths before the index loop; previously showed a literal `?`. ([`d10eab2`](https://github.com/tylern91/rqmd/commit/d10eab2)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#4](https://github.com/tylern91/rqmd/pull/4)
- `update`, `embed`, `collection add`: fix `term_width()` on Apple Silicon — `ioctl`
  must be declared variadic (`...`) to match the arm64 AAPCS64 calling convention;
  the non-variadic declaration put the `Winsize*` argument in the wrong register,
  causing `term_width()` to always return `None` and the width-clamp to never engage.
  Progress lines now overwrite in place instead of spawning a new line per update. ([`d10eab2`](https://github.com/tylern91/rqmd/commit/d10eab2)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#4](https://github.com/tylern91/rqmd/pull/4)
- `update`, `embed`, `collection add`: harden progress rendering by emitting
  `\r\x1b[2K` (erase-line) before each update and using `unwrap_or(80)` as fallback
  width so a width-detection miss can no longer cause line wrap. ([`d10eab2`](https://github.com/tylern91/rqmd/commit/d10eab2)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#4](https://github.com/tylern91/rqmd/pull/4)
- `cli`: bump `rqmd-cli` crate version so `cargo install --path` without `--force`
  correctly detects and installs new builds. ([`d10eab2`](https://github.com/tylern91/rqmd/commit/d10eab2)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#4](https://github.com/tylern91/rqmd/pull/4)

---

## [0.1.2] - 2026-06-29
### Added

- `embed`: display bytes/s throughput in progress bar (matches qmd's `formatBytes/s` metric).
  Progress line now shows: `bar% input · N chunks · D/T docs · X.X MB/s · ETA T` ([`45c6b0f`](https://github.com/tylern91/rqmd/commit/45c6b0f)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#3](https://github.com/tylern91/rqmd/pull/3)

### Fixed

- `embed`, `update`, `collection add`: clamp progress lines to terminal width via
  `term_width()` / `fit_to_width()` helpers in `format.rs`; prevents multiline smear
  when paths or stats exceed the terminal width. Progress is suppressed when not a TTY. ([`45c6b0f`](https://github.com/tylern91/rqmd/commit/45c6b0f)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#3](https://github.com/tylern91/rqmd/pull/3)
- `update`: fix advisory message branding — was `'qmd embed'`, now `'rqmd embed'`. ([`45c6b0f`](https://github.com/tylern91/rqmd/commit/45c6b0f)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#3](https://github.com/tylern91/rqmd/pull/3)
- `embed`: fix `UNIQUE constraint failed: content_vectors.vid` crash — reconcile
  HNSW `next_vid` with `MAX(content_vectors.vid)` in SQLite on startup; add in-run
  hash dedup to stop duplicate-hash drift; add `--rebuild` flag and divergence advisory. ([`45c6b0f`](https://github.com/tylern91/rqmd/commit/45c6b0f)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#3](https://github.com/tylern91/rqmd/pull/3)
- `embed`: guard embed/rerank token overflow with truncation to context window
  (`EMBED_CONTEXT_SIZE - 4` tokens); prevents `GGML_ASSERT n_ubatch >= n_tokens` abort. ([`45c6b0f`](https://github.com/tylern91/rqmd/commit/45c6b0f)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#3](https://github.com/tylern91/rqmd/pull/3)
- `fts`: normalize Tantivy BM25 score to `[0,1)` using `s/(1+s)` squash (mirrors
  qmd) so `rqmd search` never displays scores above 100%. ([`45c6b0f`](https://github.com/tylern91/rqmd/commit/45c6b0f)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#3](https://github.com/tylern91/rqmd/pull/3)
- `llm`: suppress llama.cpp INFO/WARN noise; send logs to tracing subscriber instead
  of stderr; add `add_sequence(false)` for Mean-pooling encoders. ([`45c6b0f`](https://github.com/tylern91/rqmd/commit/45c6b0f)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#3](https://github.com/tylern91/rqmd/pull/3)
- `embed`: make embed resumable across interrupts; fix `update` UNIQUE constraint;
  fix char-boundary panic on multi-byte UTF-8 (em dash, CJK) in chunker. ([`45c6b0f`](https://github.com/tylern91/rqmd/commit/45c6b0f)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#3](https://github.com/tylern91/rqmd/pull/3)
- `status`: rewrite `rqmd status` to match qmd's layout — single `Size:` line,
  per-collection multi-line blocks, `Updated`/`AST Chunking`/`Examples`/`Models`/`Tips`
  sections; correct `rqmd` branding throughout. ([`45c6b0f`](https://github.com/tylern91/rqmd/commit/45c6b0f)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#3](https://github.com/tylern91/rqmd/pull/3)

---

## [0.1.1] - 2026-06-29

### Fixed

- `collection add`: stop loading the inference backend (embed + rerank GGUF
  models) during BM25 indexing. Switched to `open_store_no_backend` +
  `index_document_fts_only` so model loading is deferred to `rqmd embed`. ([`c9e43d8`](https://github.com/tylern91/rqmd/commit/c9e43d8)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#2](https://github.com/tylern91/rqmd/pull/2)
- `rqmd embed`: clear stale `content_vectors` rows before re-embedding a
  collection. Prevents UNIQUE constraint violation on `vid` when a prior
  interrupted embed left the DB ahead of the HNSW index. ([`c9e43d8`](https://github.com/tylern91/rqmd/commit/c9e43d8)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#2](https://github.com/tylern91/rqmd/pull/2)
- CLI result display: fix hardcoded `rrrqmd://` URI scheme typo in
  `print_cli`; path labels now use the canonical `rqmd://` URI from
  `SearchResult.file`. ([`c9e43d8`](https://github.com/tylern91/rqmd/commit/c9e43d8)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#2](https://github.com/tylern91/rqmd/pull/2)

## [0.1.0] - Initial release

rqmd is a Rust port of [tobi/qmd](https://github.com/tobi/qmd), the original
TypeScript hybrid-search CLI. This is the first public release of the Rust
implementation.

### Added

- **rqmd-core** — core library crate: SQLite schema (rusqlite), Tantivy BM25
  full-text index, usearch HNSW vector index, Reciprocal Rank Fusion (RRF),
  sliding-window chunker, and the hybrid BM25+vector+RRF+cross-encoder pipeline. ([`c48550a`](https://github.com/tylern91/rqmd/commit/c48550a)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#1](https://github.com/tylern91/rqmd/pull/1)
- **rqmd-cli** — binary crate producing the `rqmd` command with subcommands:
  `query`, `search`, `vsearch`, `get`, `multi-get`, `ls`, `collection`, `context`,
  `init`, `status`, `embed`, `update`, `doctor`, `bench`, `eval`, `mcp`. ([`c48550a`](https://github.com/tylern91/rqmd/commit/c48550a)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#1](https://github.com/tylern91/rqmd/pull/1)
- **rqmd-llm** — inference backend abstraction. Default: `LlamaCppBackend` via
  `llama-cpp-2` (GGUF, Metal on macOS / CPU on Linux). Optional `ort-backend`
  feature: OrtBackend via ONNX Runtime (CoreML/CUDA/DirectML). ([`c48550a`](https://github.com/tylern91/rqmd/commit/c48550a)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#1](https://github.com/tylern91/rqmd/pull/1)
- **rqmd-mcp** — MCP server exposing `query`, `search`, `get`, `multi_get`, and
  `status` tools. Stdio and Streamable HTTP transports. ([`c48550a`](https://github.com/tylern91/rqmd/commit/c48550a)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#1](https://github.com/tylern91/rqmd/pull/1)
- **Workspace profiles**: `dev` (fast incremental), `release` (LTO thin), `dist`
  (LTO fat, symbols stripped, panic=abort) for release binaries. ([`c48550a`](https://github.com/tylern91/rqmd/commit/c48550a)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#1](https://github.com/tylern91/rqmd/pull/1)
- **CI**: `rust.yml` — macOS arm64 (default + ort-backend) + Linux x64; clippy
  `-D warnings`, fmt check, unit tests, BM25 quality eval. Dist binary artifact
  on push to `main`. ([`c48550a`](https://github.com/tylern91/rqmd/commit/c48550a)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#1](https://github.com/tylern91/rqmd/pull/1)
- **Nix flake**: reproducible dev shell with Rust stable + cmake/C++ for
  `llama-cpp-2` build dependencies. ([`c48550a`](https://github.com/tylern91/rqmd/commit/c48550a)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#1](https://github.com/tylern91/rqmd/pull/1)

### Notes

- Query expansion / HyDE (`generate_constrained`) is wired in the API but the
  generate model is not yet loaded — a deferred future phase. `query` uses
  BM25 + vector + RRF + rerank only. ([`c48550a`](https://github.com/tylern91/rqmd/commit/c48550a)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#1](https://github.com/tylern91/rqmd/pull/1)
- HF models are pinned by repository name (not digest). Model pinning by digest
  will be added in a future release. ([`c48550a`](https://github.com/tylern91/rqmd/commit/c48550a)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#1](https://github.com/tylern91/rqmd/pull/1)
- The SQLite schema is intentionally compatible with the original TypeScript `qmd`
  index format. Indexes created by `rqmd` use RFC-3339 UTC timestamps in
  `created_at`/`modified_at`/`embedded_at`. ([`c48550a`](https://github.com/tylern91/rqmd/commit/c48550a)) by [@tylern91-kat](https://github.com/tylern91-kat) in [#1](https://github.com/tylern91/rqmd/pull/1)
