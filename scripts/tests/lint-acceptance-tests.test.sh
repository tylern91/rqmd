#!/usr/bin/env bash
# lint-acceptance-tests.test.sh — Offline tests for scripts/lint-acceptance-tests.sh.
#
# Each case writes one acceptance file into a throwaway repository root and
# checks the lint's verdict and the rule it names.
#
# Usage: bash scripts/tests/lint-acceptance-tests.test.sh
set -Eeuo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
lint="$(cd "$here/.." && pwd)/lint-acceptance-tests.sh"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/crates/rqmd-cli/tests/acceptance"
suite="$work/crates/rqmd-cli/tests/acceptance/case.rs"

pass=0
fail=0
ok() { pass=$((pass + 1)); printf 'ok   %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }

# expect_clean <name> <rust source>
expect_clean() {
  printf '%s\n' "$2" > "$suite"
  if bash "$lint" "$work" > "$work/out" 2>&1; then ok "$1"; else bad "$1"; cat "$work/out"; fi
}
# expect_violation <name> <rule tag> <rust source>
expect_violation() {
  printf '%s\n' "$3" > "$suite"
  if bash "$lint" "$work" > "$work/out" 2>&1; then
    bad "$1"
  elif grep -q ":$2:" "$work/out"; then
    ok "$1"
  else
    bad "$1 (wrong rule)"
    cat "$work/out"
  fi
}

expect_clean "a checked .output() test is clean" '#[test]
fn ac_1_checked() {
    let out = cmd().output().expect("run");
    assert!(out.status.success());
}'

expect_violation "rule A: a test not named ac_N_ is rejected" NAME '#[test]
fn plain_name() {
    cmd().assert().success();
}'

expect_violation "rule B: a bare .assert() is rejected" VACUOUS '#[test]
fn ac_1_bare() {
    cmd().assert();
}'

expect_violation "rule C: an #[ignore] acceptance test is rejected" IGNORED '#[test]
#[ignore = "slow"]
fn ac_1_skipped() {
    cmd().assert().success();
}'

expect_violation "rule C: a bare #[ignore] is rejected" IGNORED '#[test]
#[ignore]
fn ac_1_skipped() {
    cmd().assert().success();
}'

expect_violation "rule D: .output() with no assertion is rejected" VACUOUS '#[test]
fn ac_1_unchecked() {
    let _out = cmd().output().expect("run");
}'

expect_violation "rule D: an indented pub async fn is still scanned" VACUOUS 'mod inner {
    #[test]
    pub async fn ac_2_unchecked() {
        let _out = cmd().output().expect("run");
    }
}'

expect_clean "rule D: an assert in the same body satisfies it" '#[test]
fn ac_1_a() {
    let out = cmd().output().expect("run");
    assert_eq!(out.status.code(), Some(0));
}
#[test]
fn ac_2_b() {
    let out = cmd().output().expect("run");
    if !out.status.success() {
        panic!("failed");
    }
}'

printf '%d passed, %d failed\n' "$pass" "$fail"
[[ $fail -eq 0 ]]
