#!/usr/bin/env bash
# run-acceptance-tests.test.sh — Offline tests for scripts/run-acceptance-tests.sh.
#
# A fake cargo on PATH prints canned libtest lines (and, for a test that could
# not run, leaves the skip marker the real test leaves), so no build is needed.
#
# Usage: bash scripts/tests/run-acceptance-tests.test.sh
set -Eeuo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
script="$(cd "$here/.." && pwd)/run-acceptance-tests.sh"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/root/crates/rqmd-cli/tests/acceptance"

cat > "$work/bin/cargo" <<'EOF'
#!/usr/bin/env bash
printf 'test output_plain::ac_1_piped ... ok\n'
printf 'test output_plain::ac_2_terminal ... ok\n'
printf 'test output_plain::ac_3_dumb ... ok\n'
if [[ "${FAKE_NO_PTY:-0}" == 1 ]]; then
  : > "$RQMD_AC_SKIP_DIR/output_plain::ac_2_terminal"
  : > "$RQMD_AC_SKIP_DIR/output_plain::ac_3_dumb"
fi
EOF
chmod +x "$work/bin/cargo"

pass=0
fail=0
ok() { pass=$((pass + 1)); printf 'ok   %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }

PATH="$work/bin:$PATH" bash "$script" "$work/root" > /dev/null 2>&1
if grep -q '"output_plain::AC-2":{"state":"passed"' "$work/root/acceptance.json"; then
  ok "a test with a terminal is recorded as passed"
else
  bad "a test with a terminal is recorded as passed"
  cat "$work/root/acceptance.json"
fi

FAKE_NO_PTY=1 PATH="$work/bin:$PATH" bash "$script" "$work/root" > /dev/null 2>&1
if grep -q '"output_plain::AC-2":{"state":"skipped"' "$work/root/acceptance.json" &&
  grep -q '"output_plain::AC-3":{"state":"skipped"' "$work/root/acceptance.json"; then
  ok "a test that could not get a terminal is recorded as skipped"
else
  bad "a test that could not get a terminal is recorded as skipped"
  cat "$work/root/acceptance.json"
fi

if grep -q '"output_plain::AC-1":{"state":"passed"' "$work/root/acceptance.json"; then
  ok "a test that ran is still passed beside the skipped ones"
else
  bad "a test that ran is still passed beside the skipped ones"
fi

printf '%d passed, %d failed\n' "$pass" "$fail"
[[ $fail -eq 0 ]]
