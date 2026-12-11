# Official container image for the MCP HTTP server

Status: Implemented (`Dockerfile`, `publish-assets.yml` image jobs; #323)

This note designs a container image that runs `rqmd mcp --http` and decides each open question before anyone builds it. No code changes with it. Every `path:line` below was read in the tree this note was written against; where a question rests on something the repo cannot answer, it is listed under Open questions instead of asserted.

## 1. Build, base image and libc linkage

### Choice

A two-stage `Dockerfile` at the repo root. The builder stage is the official `rust` image on a Debian release, at the current stable toolchain the release job also uses (`dtolnay/rust-toolchain@stable`, `.github/workflows/publish-assets.yml:98-99`), pinned by digest per release; the MSRV (`rust-version = "1.99"`, `Cargo.toml:7`) is the floor, not the target, because matching the tarball's toolchain is the point; it installs `cmake`, `clang` and `libclang-dev` (the rust image already carries the C/C++ toolchain; `bindgen` needs libclang) and runs the release build command unchanged: `cargo build --profile dist -p rqmd-cli --locked` with `LLAMA_METAL=0` (`.github/workflows/publish-assets.yml:115-118`). Reusing that command means the image binary has the same features, LTO, stripping and `panic = "abort"` as the release tarball (`Cargo.toml:28-33`), so a bug report from the image and one from the tarball are about the same build. The llama.cpp backend is the CPU one: no `cuda` or `vulkan` feature is enabled (`crates/rqmd-cli/Cargo.toml:19-24`).

The runtime stage is the `-slim` image of the same Debian release as the builder, with `ca-certificates`, `curl` and `libgomp1` installed, and the binary copied to `/usr/local/bin/rqmd`, together with `LICENSE` and `THIRD-PARTY-LICENSES.md` under `/usr/share/doc/rqmd/`, the same two files the tarball ships next to the binary (`.github/workflows/publish-assets.yml:134-144`). Building and running on the same Debian release is what makes the glibc version match by construction.

The reason for glibc and OpenSSL: the shipped Linux binary is built natively on an `ubuntu-26.04` runner (`.github/workflows/publish-assets.yml:82`) by `cargo build --profile dist -p rqmd-cli --locked` with no `--target` (`.github/workflows/publish-assets.yml:115-118`), so it is built for the runner's host triple, a dynamically linked glibc target; the `name_suffix: x86_64-unknown-linux-gnu` (`.github/workflows/publish-assets.yml:83`) only names the tarball (`.github/workflows/publish-assets.yml:143`) and does not select the target. The image builds the same way, natively on Debian with no `--target`, so it links glibc for the same reason; model downloads go through `reqwest` with `default-tls` (`crates/rqmd-llm/Cargo.toml:32`), and the Linux dist build links no system OpenSSL (`openssl-sys` stays in the lockfile only through optional paths such as the `ort` feature) (the `ldd` output of the built image lists `libgomp`, `libstdc++`, `libgcc_s`, `libm`, `libmvec` and `libc` only); llama.cpp (`llama-cpp-2`, `crates/rqmd-llm/Cargo.toml:33`) is C++ and needs `libstdc++`. The implementation runs `ldd /usr/local/bin/rqmd` in the runtime stage during the build and fails on any `not found`, so the exact library set is checked rather than guessed (see Open questions on OpenMP).

Size budget: a Debian slim base plus those three packages plus one stripped binary. The target is under 150 MB uncompressed per architecture without models; the arm64 image built for #323 unpacks to 168 MB (about 55 MB compressed), of which the binary is 46 MB and most of the rest is the Debian base and `curl` with its libraries. That is over the budget; dropping `curl` for a built-in probe is the lever if it matters.

### Rejected alternatives

- Repackaging the release tarball instead of building: `docker build .` must work from a checkout (issue AC), and there is no arm64 Linux tarball to repackage (the release matrix has only `aarch64-apple-darwin` and `x86_64-unknown-linux-gnu`, `.github/workflows/publish-assets.yml:78-84`).
- Alpine / musl: the repo builds no musl target, and llama.cpp plus native-tls on musl is untested here; a static build would be a new, unsupported configuration shipped first in the image.
- `distroless` or `scratch`: no shell and no HTTP client, so the healthcheck in section 5 would need a new rqmd subcommand. Debian slim with `curl` costs a few MB and needs no code change.

## 2. Where the index, models and documents live

### Choice

Three mounts, all configured through variables the binary already reads, so nothing depends on `$HOME`:

| Purpose | Container path | How rqmd finds it | Mode |
|---|---|---|---|
| Index | `/data/index` | `ENV RQMD_INDEX_DIR=/data/index` (`crates/rqmd-cli/src/main.rs:19`, first in the order at `crates/rqmd-cli/src/store.rs:27-34`) | read-write |
| Model cache | `/data/models` | `ENV HF_HOME=/data/models`; models land in `/data/models/hub/` (`docs/MODELS.md:82`) | read-write, or read-only with `HF_HUB_OFFLINE=1` |
| Documents | same absolute path as at index time | `collection add` canonicalizes the root before storing it (`crates/rqmd-cli/src/commands/collection.rs:162-164`, `:128`) | read-only for the server |

The index volume must be writable even for a server that never re-indexes: the server writes `mcp.pid` into the index directory once it binds (`crates/rqmd-cli/src/commands/mcp.rs:82`, `crates/rqmd-cli/src/daemon.rs:67-69`, `:75`). Setting `RQMD_INDEX_DIR` also makes the index `Explicit`, so the `.rqmd/` lookup in the working directory (`crates/rqmd-cli/src/store.rs:36-40`) never applies inside the container.

Document roots must be mounted at the path the index recorded, because the stored path is the canonical one. The documented pattern is to index inside the container (section 4) against a fixed mount such as `/docs/<name>`. An index built on the host and mounted in works only if the documents are mounted at their host paths too; on macOS those are `/Users/...` paths, which is legal in a Linux container but easy to get wrong. Whether a macOS-built index file set is byte-portable to Linux is not verified (Open questions).

### Rejected alternative

One volume holding both index and models under `$HOME/.cache`: the index defaults to `dirs::cache_dir()` (`crates/rqmd-cli/src/store.rs:43-46`) and models to `~/.cache/huggingface/hub/` (`docs/MODELS.md:80`), so a single `~/.cache` mount would work, but it couples two lifecycles: the model cache is shared across indexes and worth keeping, while an index is per corpus and gets cleared. Separate mounts let one model volume serve several index containers.

## 3. Models: baked in or downloaded

### Choice

Not baked. The image ships no model weights; models download into the `/data/models` volume on first use. The HTTP server already starts a background prefetch at startup without waiting for it (`crates/rqmd-mcp/src/lib.rs:387-388`, `crates/rqmd-mcp/src/prefetch.rs:60`, `:74-80`), so a fresh container begins the download before the first query. Air-gapped users pre-seed the volume by copying the `models--<org>--<repo>` directories into `/data/models/hub/` and set `HF_HUB_OFFLINE=1`, which makes a missing model an error naming the file instead of a request (`docs/MODELS.md:82`, `docs/MODELS.md:84`).

Cost of this choice: a cold start on an empty model volume downloads about 900 MB for embed and rerank, about 2.6 GB with query expansion (`docs/MODELS.md:80`). `search`, `get` and `status` are index lookups (`docs/MCP.md:147-148`); `query` needs the embedding and rerank models, so it is the call that pays for an unfinished download. Later starts with the volume kept pay nothing.

### Rejected alternative

Baking the models: the image grows from the section 1 budget to roughly 1 GB (embed + rerank) or roughly 2.6 GB (with expansion) per architecture, pushed again on every release even when the model pins did not change, and pulled in full by users who only run `search`. It also redistributes third-party weights from the project's registry, which needs a licence check this note cannot do (Open questions). A separate, optional `-models` tag is possible later without changing the base design.

## 4. `update` and `embed` as one-shot containers

### Choice

Same image, different command. The image's `ENTRYPOINT` is `["rqmd"]` and the server is the default `CMD` (section 6), so `docker run --rm -v idx:/data/index -v models:/data/models -v /path/to/notes:/docs/notes:ro <image> update` and `... embed` run beside the server against the same volumes. Writers and a running server are coordinated by the index lock: a refresh pass that finds the lock held by another process does not run and the search still answers (`docs/MCP.md:307-309`). Search tools read through read-only store handles (`docs/MCP.md:147-151`).

For the server's own `refresh: true` path, an explicit `--index-dir`/`RQMD_INDEX_DIR` index is refreshed without `--allow-refresh` (`crates/rqmd-cli/src/main.rs:292-296`); whether collections under `/docs/...` count as outside the project for that pass (`docs/MCP.md:300-303`) was not traced and is listed under Open questions.
### Rejected alternative

A supervisor or cron inside the server container: it adds a process manager to the image and hides scheduling from the orchestrator that already runs the container. Users who want periodic re-indexing schedule the one-shot container with their host's scheduler.

## 5. Non-loopback opt-in and the Host allowlist

### Choice

The default command binds `0.0.0.0` inside the container and passes the opt-in flag explicitly:

`CMD ["mcp", "--http", "--host", "0.0.0.0", "--allow-non-loopback"]`

The port is left to `RQMD_MCP_PORT` (default 8181, `crates/rqmd-cli/src/main.rs:275`) rather than passed as `--port`, because an explicit flag would override the variable and the healthcheck in section 6 reads the same variable.

Without `--allow-non-loopback` (or `RQMD_MCP_ALLOW_NON_LOOPBACK=1`, `crates/rqmd-cli/src/main.rs:287-288`) the server refuses to start: `run_mcp` bails with `refusing to bind the MCP server to non-loopback host ...` when `--http` is set and the host is not `127.0.0.1`, `localhost` or `::1` (`crates/rqmd-cli/src/commands/mcp.rs:21-30`, `crates/rqmd-cli/src/daemon.rs:63-65`). `0.0.0.0` is explicitly non-loopback (`crates/rqmd-cli/src/daemon.rs:849-858`). So a user who overrides `CMD` and drops the flag gets that refusal, not a silently exposed server. The flag lives in `CMD`, not in an `ENV`, so `docker inspect` shows it and a one-shot `update` container does not inherit it.

Binding `0.0.0.0` is needed because Docker's port publishing forwards to the container's network interface, not its loopback. The exposure is then limited on the host side: every documented example publishes on loopback only, `-p 127.0.0.1:8181:8181`.

The Host allowlist is the constraint this design works around, not changes. `run_http` builds it as `localhost`, `127.0.0.1` and the bind host (`crates/rqmd-mcp/src/lib.rs:390-394`), so inside the container it is `localhost`, `127.0.0.1`, `0.0.0.0`. Every request whose `Host` (port stripped) is not on that list gets 403 `host not allowed` before it reaches `/health` or `/mcp` (`crates/rqmd-mcp/src/lib.rs:258-263`, `:286-300`, `:322-325`). What follows:

- A client on the Docker host using `http://127.0.0.1:8181/mcp` or `http://localhost:8181/mcp` sends an allowed Host and works.
- A client on the host using `http://[::1]:8181` is refused: `[::1]` is only on the list when it is the bind host.
- Another container reaching the server by its Compose service name (`Host: rqmd:8181`) is refused, and so is any remote client using the Docker host's LAN name or IP. The image therefore serves only loopback-published clients. That is the safe default for an unauthenticated server (`docs/MCP.md:139-143`), and it is the documented limitation: the image is not a shared network service.
- rmcp's Origin check on `/mcp` lists `http://<host>:<port>` with the container port (`crates/rqmd-mcp/src/lib.rs:358-366`). Publishing on a different host port (`-p 127.0.0.1:9000:8181`) passes the Host check but would fail for a client that sends an `Origin` header. The docs tell users to keep the published port equal to the container port, changing both together through `-e RQMD_MCP_PORT=<n> -p 127.0.0.1:<n>:<n>`.

### Rejected alternatives

- `ENV RQMD_MCP_ALLOW_NON_LOOPBACK=1` in the image: invisible in the command line and applies to any `rqmd mcp --host <anything>` a user runs in the image, removing the refusal everywhere instead of for the one default bind.
- Running with `--network host` and binding `127.0.0.1`: avoids the opt-in, but host networking does not behave the same way on Docker Desktop for macOS as on Linux, and it shares the host's network namespace.
- Adding a configurable extra-hosts list so Compose service names work: that is a code change to a security control and belongs to its own issue with its own threat review, not to packaging.

## 6. Non-root user and healthcheck

### Choice

The runtime stage creates a system user with a fixed UID/GID (10001), creates `/data/index` and `/data/models` owned by it, declares both as `VOLUME`s, and ends with `USER 10001:10001`. Because every path comes from `RQMD_INDEX_DIR` and `HF_HOME`, running with `--user "$(id -u):$(id -g)"` against host bind mounts also works without a home directory. The server shuts down cleanly on SIGTERM (`crates/rqmd-mcp/src/lib.rs:331-352`), which is what `docker stop` sends; `ENTRYPOINT` uses the exec form so rqmd is PID 1 and receives it.

`HEALTHCHECK CMD curl -fsS "http://127.0.0.1:${RQMD_MCP_PORT:-8181}/health" || exit 1`. `/health` returns only `{"status":"ok"}` (`crates/rqmd-mcp/src/lib.rs:210-221`) and the probe's Host is `127.0.0.1`, which is always allowed. It stays responsive during a long `query` because tool calls run on the blocking pool (`docs/MCP.md:149-151`).

### Rejected alternative

`rqmd mcp status` as the probe: it goes through the pidfile in the index directory (`crates/rqmd-cli/src/commands/mcp.rs:118`) and daemon lifecycle code, so its result depends on volume state, and its exit code was not designed as a probe contract.

## 7. Release job: multi-arch, tags only, signing and provenance

### Choice

A new job in `.github/workflows/publish-assets.yml`, next to `upload-assets`. That workflow only runs as `workflow_call` from `release.yml` after the signed tag is pushed (`.github/workflows/release.yml:283-288`, `:319-330`) or by manual dispatch for an existing tag (`.github/workflows/publish-assets.yml:6`, `:46`), and it checks out `inputs.tag` (`.github/workflows/publish-assets.yml:92-96`). On the `workflow_call` path the tag is the one `release.yml` just created; on the manual path `inputs.tag` is a free-form string (`.github/workflows/publish-assets.yml:43-48`). So the image job must itself refuse any `inputs.tag` that is not `vX.Y.Z` and does not resolve to an existing tag before it builds or pushes; with that guard, images are pushed only for release tags, never on branches or PRs. A PR-time job may run `docker build .` without pushing, to keep the Dockerfile from rotting.

- Architectures: native runners per arch, `ubuntu-26.04` for amd64 (already used, `.github/workflows/publish-assets.yml:82`) and `ubuntu-26.04-arm` for arm64 (already used, `.github/workflows/publish-assets.yml:157`). Each pushes by digest; a final step merges the two into one multi-arch manifest.
- Version check: like the tarball job (`.github/workflows/publish-assets.yml:120-132`), run `rqmd --version` in the built image and fail if it differs from the tag.
- Registry: GHCR under the repository owner, tags `vX.Y.Z`, `X.Y` and `latest`, using `GITHUB_TOKEN` with `packages: write`.
- Permissions: a called workflow cannot hold more than its caller grants, and `release.yml` grants only `contents: write`, `pull-requests: write` and `actions: read` (`.github/workflows/release.yml:22-26`). The implementation therefore also changes the `publish` job in `release.yml` (`.github/workflows/release.yml:319-330`) to grant `packages: write`, `id-token: write` and `attestations: write`, and declares them on the image job only inside `publish-assets.yml`. That is a change to the release workflow's permissions and should be reviewed as such.
- Signing: keyless signature of the manifest digest via GitHub OIDC (`id-token: write`), plus a SLSA build-provenance attestation and an SBOM attached to the digest. The release tags are GPG-signed today (`.github/workflows/release.yml:282-287`); the image signature is separate because a tag signature does not cover registry content. The specific actions and versions are chosen and pinned by SHA in the implementation PR.

### Rejected alternatives

- QEMU emulation for arm64 on an amd64 runner: compiling llama.cpp and a fat-LTO Rust binary under emulation is many times slower and would dominate release time; native arm runners already exist in this workflow.
- A separate workflow triggered by `push: tags`: it would duplicate the tag-to-asset wiring (tag input, checkout of the tag, manual re-run for an existing tag) that `publish-assets.yml` already owns, and would run in parallel with, rather than after, the release that created the tag.

Risk: the arm64 image is the first arm64 Linux artifact this project publishes. arm64 Linux is already built and tested in PR CI whenever a PR changes Rust code: the `build-linux` job in `.github/workflows/rust.yml` (`:165`, gated by `needs.changes.outputs.rust` at `:167-168`) has an `ubuntu-26.04-arm` leg (`:182-184`) that runs `cargo build --workspace --locked` and `cargo test --workspace --locked` with `LLAMA_METAL=0` (`:217-226`). That leg uses the default dev profile, not `--profile dist` (fat LTO, one codegen unit, `panic = "abort"`, `Cargo.toml:28-33`), and nothing releases its output, so a failure specific to the dist profile on arm64 (for example a link-time problem under fat LTO) would first show up in the tagged `publish` run. The PR-time `docker build .` job from the paragraph above, run on the arm64 runner too, covers that gap without a separate dist build in `rust.yml`.

## Acceptance-criteria map

| Issue AC | Answered in |
|---|---|
| Multi-stage build of `rqmd-cli` with the CPU llama.cpp backend; base image and size budget | Section 1 |
| Models baked in or downloaded on first run into a mounted cache volume | Section 3 |
| Volumes: index directory, model cache, document roots | Section 2 |
| `update` and `embed` as one-shot containers beside the server | Section 4 |
| Release job: multi-arch push on tags only, signing and provenance | Section 7 |
| How the non-loopback opt-in is set in the image, and that it is refused without it | Section 5 (`CMD` passes `--allow-non-loopback`; `crates/rqmd-cli/src/commands/mcp.rs:21-30` refuses without it) |
| Implementation issue filed with the three criteria | Implementation issue draft below |

## Implementation issue draft

Title: Build and publish an official container image for `rqmd mcp --http`

Problem: rqmd ships release tarballs, a Homebrew formula and a Nix flake, but no container image, so running the HTTP MCP server in a container means writing a Dockerfile by hand and working out the non-loopback opt-in, the Host allowlist and the model cache location. The design is in `docs/design/mcp-container-image.md`.

Acceptance criteria:

- [ ] `docker build .` at the repo root succeeds and produces an image whose `docker run --rm <image> --version` prints the version in `Cargo.toml` (`[workspace.package] version`).
- [ ] The build fails if `ldd /usr/local/bin/rqmd` in the runtime stage reports any library `not found`.
- [ ] With a mounted, already-built index at `/data/index` and `-p 127.0.0.1:8181:8181`, an MCP client calling the `status` tool over `http://127.0.0.1:8181/mcp` gets the index status, and `curl -fsS http://127.0.0.1:8181/health` returns `{"status":"ok"}`.
- [ ] Overriding the command to `mcp --http --host 0.0.0.0` without `--allow-non-loopback` exits non-zero with the `refusing to bind the MCP server to non-loopback host` error.
- [ ] A request to the running container with `Host: rqmd:8181` gets 403 (documents the loopback-only scope).
- [ ] The container runs as a non-root UID, and `docker stop` ends it with exit status 0 within the default grace period.
- [ ] Images are pushed only from `publish-assets.yml` for a release tag (amd64 and arm64, one manifest), signed and carrying a provenance attestation; no workflow pushes an image on a branch or PR.
- [ ] A manual `publish-assets.yml` dispatch with a `tag` that is not `vX.Y.Z`, or not an existing tag, fails in the image job before any build or push.
- [ ] `docs/INSTALL.md` and `docs/MCP.md` document the image, the three mounts, the loopback-only port publishing and the one-shot `update`/`embed` usage.

## Open questions

- OpenMP: answered. The Linux binary links `libgomp.so.1` dynamically, so the runtime stage installs `libgomp1`; a build without it fails the `ldd` check.
- `metal` on Linux: the Linux release build uses default features, which include `metal` (`crates/rqmd-cli/Cargo.toml:20`), with `LLAMA_METAL=0`. Neither rqmd crate has a `build.rs` that reads `LLAMA_METAL`, so what that variable does in the build was not verified; the image copies the release command so it inherits whatever the release does.
- `HF_HUB_CACHE`: `docs/MODELS.md:82` (corrected in #321) and `crates/rqmd-llm/src/hub.rs:47` now agree that it is honoured. This design uses `HF_HOME` only, which works either way.
- Builder image tag: the official `rust` tag and digest for the chosen Debian release are picked at implementation time; the toolchain it carries must be at least the MSRV.
- Refresh scope: whether `refresh: true` re-indexes collections mounted under `/docs/...` without `--allow-external-paths` (`docs/MCP.md:300-303`) was not traced.
- Leftover `mcp.pid`: on a persistent index volume the pidfile from a previous container survives a crash. `live_owner_refusal` (`crates/rqmd-cli/src/daemon.rs:191`, called at `crates/rqmd-cli/src/commands/mcp.rs:60-65`) refuses startup for a recorded daemon that answers with the recorded pid for the same index directory (one that answers for another index is `Foreign` and not refused, `crates/rqmd-cli/src/daemon.rs:167-186`), or whose pid is alive but unresponsive or cannot be checked (`AliveUnverified`, including a record without a process start time). It does not refuse for a recorded pid that is gone or alive with a different process start time (`check_recorded_process`, `crates/rqmd-cli/src/daemon.rs:235`; stale-pidfile test at `crates/rqmd-cli/src/daemon.rs:620`). So a new container whose PID 1 is the server, started at a different time from the recorded one, is treated as stale and not refused. Still open: a start-time match within `START_TIME_SLACK_SECS` could still happen by pid reuse, and a record without a start time refuses as unverified even when its pid now belongs to an unrelated process. Neither was exercised in a container.
- Index portability: whether an index built on macOS (SQLite, Tantivy, `hnsw.usearch`, `crates/rqmd-cli/src/store.rs:95-100`) opens unchanged on Linux in the container was not tested.
- Model redistribution: whether the licences of the three default models permit shipping them inside a published image was not checked; it only matters if a `-models` variant is ever built.
- Registry owner and image name on GHCR are a maintainer decision.
