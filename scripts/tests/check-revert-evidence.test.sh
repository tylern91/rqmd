#!/usr/bin/env bash
# check-revert-evidence.test.sh — Offline tests for scripts/check-revert-evidence.sh.
#
# Each case builds a throwaway git repository whose "main" branch is the base
# and whose "pr" branch carries the change under test, with the user's own git
# configuration hidden.
#
# Usage: bash scripts/tests/check-revert-evidence.test.sh
set -Eeuo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
script="$(cd "$here/.." && pwd)/check-revert-evidence.sh"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

export GIT_CONFIG_GLOBAL="$work/gitconfig"
export GIT_CONFIG_NOSYSTEM=1
printf '[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n' > "$GIT_CONFIG_GLOBAL"
export REVERT_BASE=main

pass=0
fail=0
ok() { pass=$((pass + 1)); printf 'ok   %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }

acdir="crates/rqmd-cli/tests/acceptance"
ledger="$acdir/revert-ledger.tsv"

# new_repo <dir>: a repo on main holding suite foo with ac_1 and its ledger row.
new_repo() {
  local d="$1"
  mkdir -p "$d/$acdir"
  git -C "$d" init -q
  printf '#[test]\nfn ac_1_old() {\n    assert!(true);\n}\n' > "$d/$acdir/foo.rs"
  printf '# header\nfoo\t1\t%s\t2026-01-01\n' "$(printf '1%.0s' {1..40})" > "$d/$ledger"
  git -C "$d" add -A
  git -C "$d" commit -q -m base
  git -C "$d" checkout -q -b pr
}

# add_test <dir> <body-line>: append ac_2 to foo.rs, commit, print the sha.
add_test() {
  local d="$1"
  printf '\n#[test]\nfn ac_2_new() {\n    %s\n}\n' "$2" >> "$d/$acdir/foo.rs"
  git -C "$d" commit -q -am "add ac_2"
  git -C "$d" rev-parse HEAD
}

# set_row <dir> <ac> <sha>: replace the ledger with the header, the old row and one new row.
set_row() {
  printf '# header\nfoo\t1\t%s\t2026-01-01\nfoo\t%s\t%s\t2026-02-02\n' "$(printf '1%.0s' {1..40})" "$2" "$3" > "$1/$ledger"
  git -C "$1" commit -q -am "ledger"
}

run() { bash "$script" "$1"; }

# 1. A row whose sha is a PR commit at which the test body matches HEAD passes.
d="$work/valid"; new_repo "$d"
sha="$(add_test "$d" 'assert!(true);')"; set_row "$d" 2 "$sha"
if run "$d" > "$work/out" 2>&1; then ok "row tied to the changed test passes"; else bad "row tied to the changed test passes"; cat "$work/out"; fi

# 2. A changed test whose only ledger row is for a different AC fails.
d="$work/other-ac"; new_repo "$d"
add_test "$d" 'assert!(true);' > /dev/null
if run "$d" > "$work/out" 2>&1; then bad "changed test with only another AC's row fails"; else ok "changed test with only another AC's row fails"; fi

# 3. A row with a sha that names no commit fails.
d="$work/fake-sha"; new_repo "$d"
add_test "$d" 'assert!(true);' > /dev/null; set_row "$d" 2 "$(printf '0%.0s' {1..40})"
if run "$d" > "$work/out" 2>&1; then bad "row with a nonexistent sha fails"; else ok "row with a nonexistent sha fails"; fi

# 4. A row whose sha predates the PR (a base commit) fails.
d="$work/old-sha"; new_repo "$d"
add_test "$d" 'assert!(true);' > /dev/null; set_row "$d" 2 "$(git -C "$d" rev-parse main)"
if run "$d" > "$work/out" 2>&1; then bad "row with a sha from before the PR fails"; else ok "row with a sha from before the PR fails"; fi

# 5. A test edited after its row's sha needs a fresh row.
d="$work/stale"; new_repo "$d"
sha="$(add_test "$d" 'assert!(true);')"; set_row "$d" 2 "$sha"
sed -i.bak 's/fn ac_2_new() {/fn ac_2_new() {\n    let _edited = 1;/' "$d/$acdir/foo.rs"; rm -f "$d/$acdir/foo.rs.bak"
git -C "$d" commit -q -am "edit ac_2"
if run "$d" > "$work/out" 2>&1; then bad "test edited after its row's sha fails"; else ok "test edited after its row's sha fails"; fi

# 6. A test whose body is unchanged from the base keeps passing on its old row.
d="$work/unchanged"; new_repo "$d"
sha="$(add_test "$d" 'assert!(true);')"; set_row "$d" 2 "$sha"
if run "$d" > "$work/out" 2>&1; then ok "unchanged ac_1 keeps its older row"; else bad "unchanged ac_1 keeps its older row"; cat "$work/out"; fi

# 7. An indented or pub fn is found, so it cannot dodge the check.
d="$work/forms"; new_repo "$d"
printf '\nmod inner {\n    #[test]\n    pub fn ac_3_hidden() {\n        assert!(true);\n    }\n}\n' >> "$d/$acdir/foo.rs"
git -C "$d" commit -q -am "add ac_3"
if run "$d" > "$work/out" 2>&1; then bad "indented pub fn without a row fails"; else ok "indented pub fn without a row fails"; fi

printf '%d passed, %d failed\n' "$pass" "$fail"
[[ $fail -eq 0 ]]
