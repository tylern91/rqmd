# syntax=docker/dockerfile:1
# Image for `rqmd mcp --http`. Design: docs/design/mcp-container-image.md.
# Builder and runtime use the same Debian release so the glibc the binary
# links against is the one it runs on.

ARG RUST_IMAGE=rust:1.100.1-trixie@sha256:df62ac7989cb1de3fe91497ed50fdb5148534baafcb75bdabef0a5f7b965f7a2
ARG RUNTIME_IMAGE=debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0

FROM ${RUST_IMAGE} AS builder
RUN apt-get update -qq \
 && apt-get install -y --no-install-recommends cmake clang libclang-dev \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
# Same command and profile as the release tarball, so the image and the
# tarball are the same build. The target dir is a cache mount, so the binary
# is copied out inside the same RUN.
ENV LLAMA_METAL=0
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --profile dist -p rqmd-cli --locked \
 && install -D -m 0755 target/dist/rqmd /out/rqmd
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo install cargo-about --version 0.9.2 --locked --features cli \
 && bash scripts/gen-third-party-licenses.sh /out/THIRD-PARTY-LICENSES.md

FROM ${RUNTIME_IMAGE}
LABEL org.opencontainers.image.source="https://github.com/tylern91/rqmd" \
      org.opencontainers.image.licenses="MIT"
RUN apt-get update -qq \
 && apt-get install -y --no-install-recommends ca-certificates curl libgomp1 \
 && rm -rf /var/lib/apt/lists/*
COPY --from=builder /out/rqmd /usr/local/bin/rqmd
COPY --from=builder /out/THIRD-PARTY-LICENSES.md /usr/share/doc/rqmd/THIRD-PARTY-LICENSES.md
COPY LICENSE /usr/share/doc/rqmd/LICENSE
# Fail the build on a shared library the runtime image does not have.
RUN out="$(ldd /usr/local/bin/rqmd)" && echo "$out" \
 && if echo "$out" | grep -q 'not found'; then echo 'missing shared library' >&2; exit 1; fi
RUN groupadd --system --gid 10001 rqmd \
 && useradd --system --uid 10001 --gid 10001 --no-create-home --shell /usr/sbin/nologin rqmd \
 && mkdir -p /data/index /data/models \
 && chown 10001:10001 /data/index /data/models
ENV RQMD_INDEX_DIR=/data/index \
    HF_HOME=/data/models \
    RQMD_MCP_PORT=8181
VOLUME ["/data/index", "/data/models"]
EXPOSE 8181
USER 10001:10001
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD curl -fsS "http://127.0.0.1:${RQMD_MCP_PORT}/health" || exit 1
ENTRYPOINT ["rqmd"]
# Inside a container the server must bind 0.0.0.0 to be reachable through a
# published port; the opt-in is on the command line so it is visible and does
# not carry over to one-shot commands. Publish on loopback only:
# -p 127.0.0.1:8181:8181.
CMD ["mcp", "--http", "--host", "0.0.0.0", "--allow-non-loopback"]
