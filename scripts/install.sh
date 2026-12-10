#!/usr/bin/env bash
# install.sh — content-aware install for rqmd
#
# cargo install --path skips reinstalling when the crate version hasn't changed.
# This script bypasses that version check: cargo build fingerprints source files,
# so a no-op build means no rebuild, and we copy whatever binary just came out
# into the cargo bin dir. No --force, no manual version bump required.
#
# Usage:
#   ./scripts/install.sh                        # dist profile (default)
#   RQMD_PROFILE=release ./scripts/install.sh   # release profile
#   ./scripts/install.sh --features ort-backend # pass extra cargo flags through
set -euo pipefail

PROFILE="${RQMD_PROFILE:-dist}"
BIN_DIR="${CARGO_HOME:-$HOME/.cargo}/bin"

# Build (cargo's fingerprint makes this a no-op when nothing changed)
cargo build --profile "$PROFILE" -p rqmd-cli "$@"

# Ask cargo for the target directory so CARGO_TARGET_DIR, build.target-dir and
# the caller's cwd are all honoured.
metadata="$(cargo metadata --format-version 1 --no-deps)"
if [[ ! "$metadata" =~ \"target_directory\":\"([^\"]+)\" ]]; then
  echo "install.sh: could not read target_directory from cargo metadata" >&2
  exit 1
fi
TARGET_DIR="${BASH_REMATCH[1]}"

# 'dev' profile writes to debug/, everything else to <profile>/
if [[ "$PROFILE" == "dev" ]]; then
  OUT_DIR="$TARGET_DIR/debug"
else
  OUT_DIR="$TARGET_DIR/$PROFILE"
fi

# install(1) does not promise an atomic replace on every platform, so copy to a
# temp file in the destination directory and rename it over the old binary.
tmp_bin="$(mktemp "$BIN_DIR/.rqmd.XXXXXX")"
trap 'rm -f "$tmp_bin"' EXIT
install -m 0755 "$OUT_DIR/rqmd" "$tmp_bin"
mv -f "$tmp_bin" "$BIN_DIR/rqmd"

echo "installed rqmd → $BIN_DIR/rqmd ($("$BIN_DIR/rqmd" --version 2>/dev/null || echo 'version unknown'))"
