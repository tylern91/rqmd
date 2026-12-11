# Installation

[← README](../README.md)

### Homebrew (macOS / Linux — prebuilt, no compile)

```sh
brew tap tylern91/rqmd
brew trust tylern91/rqmd  # required on Homebrew ≥4.5
brew install rqmd
```

> The formula downloads a prebuilt binary — no Rust toolchain, cmake, or C++ compiler required.
> macOS arm64 and Linux x86_64 are supported. Other platforms: use the source build below.

### cargo install (source build, cross-platform)

Requires Rust stable ≥1.99 (the MSRV, enforced by a pinned CI job), cmake ≥3.14, and a C/C++ toolchain (builds llama.cpp and `aws-lc-sys`, the TLS crypto library behind model downloads, from source; no NASM or Go is needed on macOS arm64 or Linux x86_64).

```sh
cargo install --git https://github.com/tylern91/rqmd --locked rqmd-cli
```

On Linux, Metal is not available — prefix with `LLAMA_METAL=0`:

```sh
LLAMA_METAL=0 cargo install --git https://github.com/tylern91/rqmd --locked rqmd-cli
```

### Prebuilt binary (manual download)

Download from the [latest GitHub Release](https://github.com/tylern91/rqmd/releases/latest),
then verify and install. Asset names carry the version (e.g.
`rqmd-v0.8.0-aarch64-apple-darwin.tar.gz`), so resolve the tag first rather than guessing
an unversioned filename:

```sh
VERSION="$(curl -fsSL https://api.github.com/repos/tylern91/rqmd/releases/latest | grep -m1 '"tag_name"' | cut -d'"' -f4)"

# macOS arm64
curl -fLO "https://github.com/tylern91/rqmd/releases/download/${VERSION}/rqmd-${VERSION}-aarch64-apple-darwin.tar.gz"
curl -fLO "https://github.com/tylern91/rqmd/releases/download/${VERSION}/rqmd-${VERSION}-aarch64-apple-darwin.tar.gz.sha256"
shasum -a 256 -c "rqmd-${VERSION}-aarch64-apple-darwin.tar.gz.sha256"
tar -xf "rqmd-${VERSION}-aarch64-apple-darwin.tar.gz"
install -m 0755 rqmd ~/.local/bin/rqmd   # or /usr/local/bin/rqmd

# Linux x86_64
curl -fLO "https://github.com/tylern91/rqmd/releases/download/${VERSION}/rqmd-${VERSION}-x86_64-unknown-linux-gnu.tar.gz"
curl -fLO "https://github.com/tylern91/rqmd/releases/download/${VERSION}/rqmd-${VERSION}-x86_64-unknown-linux-gnu.tar.gz.sha256"
shasum -a 256 -c "rqmd-${VERSION}-x86_64-unknown-linux-gnu.tar.gz.sha256"
tar -xf "rqmd-${VERSION}-x86_64-unknown-linux-gnu.tar.gz"
install -m 0755 rqmd ~/.local/bin/rqmd
```

### From source (recommended while in development)

Requirements: Rust stable (≥1.99, the MSRV, enforced by a pinned CI job), cmake ≥3.14 (cmake 4.x supported), Xcode Command Line Tools (macOS) or `build-essential` (Linux). The same toolchain builds `aws-lc-sys`: its build script compiles it with the C compiler and falls back to cmake only where it has no pre-generated bindings.

```sh
# Clone the repo
git clone https://github.com/tylern91/rqmd
cd rqmd

# Development build (fast, debug symbols)
cargo build -p rqmd-cli

# Optimized release binary (~60MB, fat LTO + stripped)
cargo build --profile dist -p rqmd-cli
# → target/dist/rqmd

# Install to ~/.cargo/bin/ (content-aware: rebuilds only when source changed)
./scripts/install.sh
```

> **Why not `cargo install --path`?** `cargo install` skips reinstalling when the crate version
> is unchanged, so source changes without a version bump are silently ignored. `scripts/install.sh`
> uses `cargo build`'s fingerprinting instead — it rebuilds only when something actually changed,
> then copies the fresh binary into `~/.cargo/bin/`. No `--force`, no manual version bump.

### With ONNX Runtime backend (CoreML / CUDA / DirectML)

```sh
cargo build --profile dist -p rqmd-cli --features ort-backend
# or install directly:
./scripts/install.sh --features ort-backend
```

This downloads the ONNX Runtime library at build time. The resulting binary
supports CoreML (Apple Neural Engine on macOS), CUDA (NVIDIA GPU), and DirectML
(Windows GPU) in addition to the CPU fallback.

### Container image (MCP HTTP server)

Each release publishes a multi-arch
(`linux/amd64`, `linux/arm64`) image that runs `rqmd mcp --http`:
`ghcr.io/tylern91/rqmd:vX.Y.Z` (also `X.Y` and `latest`). The image is signed
keylessly with cosign and carries a build-provenance attestation:

```sh
cosign verify ghcr.io/tylern91/rqmd:vX.Y.Z \
  --certificate-identity-regexp '^https://github.com/tylern91/rqmd/\.github/workflows/publish-assets\.yml@' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
gh attestation verify oci://ghcr.io/tylern91/rqmd:vX.Y.Z --repo tylern91/rqmd
```

To build it yourself from a checkout: `docker build -t rqmd .` (the same
`--profile dist` build as the release tarball, on Debian trixie).

The image ships no model weights. It reads three mounts:

| Mount | Path in the container | Notes |
|---|---|---|
| Index | `/data/index` (`RQMD_INDEX_DIR`) | Read-write, even for a server that never re-indexes: it writes `mcp.pid` there. |
| Model cache | `/data/models` (`HF_HOME`) | Models download here on first use (about 900 MB for embed and rerank). Keep the volume between runs. With `HF_HUB_OFFLINE=1` it can be pre-seeded instead (see [MODELS.md](MODELS.md)). |
| Documents | any fixed path, for example `/docs/notes` | Read-only. Index and serve with the same path: the index stores the absolute path it was given. |

Index and embed with one-shot containers on the same volumes, then start the server:

```sh
docker volume create rqmd-index; docker volume create rqmd-models
run() { docker run --rm -v rqmd-index:/data/index -v rqmd-models:/data/models \
  -v "$HOME/notes:/docs/notes:ro" ghcr.io/tylern91/rqmd:vX.Y.Z "$@"; }
run collection add /docs/notes
run update
run embed

docker run -d --name rqmd -p 127.0.0.1:8181:8181 \
  -v rqmd-index:/data/index -v rqmd-models:/data/models \
  -v "$HOME/notes:/docs/notes:ro" ghcr.io/tylern91/rqmd:vX.Y.Z
curl -fsS http://127.0.0.1:8181/health   # {"status":"ok"}
```

Point MCP clients at `http://127.0.0.1:8181/mcp`. Publish the port on loopback
only (`-p 127.0.0.1:8181:8181`) and keep the host port equal to the container
port; see [MCP.md](MCP.md#running-in-a-container) for why the image serves only
loopback-published clients. The container runs as UID 10001; when you bind-mount
host directories instead of volumes, make them writable for that UID or pass
`--user "$(id -u):$(id -g)"`.

### Linux

```sh
sudo apt-get install cmake build-essential
cargo build -p rqmd-cli
```

For a fully static MUSL binary (no glibc dependency):

```sh
rustup target add x86_64-unknown-linux-musl
RUSTFLAGS="-C target-feature=+crt-static" \
  cargo build --profile dist -p rqmd-cli --target x86_64-unknown-linux-musl
```
