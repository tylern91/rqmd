#!/usr/bin/env bash
# check-revert-evidence.sh — the ac-gate's revert-evidence check.
#
# Every acceptance test (ac_N) that a PR adds or edits needs a row in
# crates/rqmd-cli/tests/acceptance/revert-ledger.tsv. A row only counts when it
# is tied to that version of the test:
#   - its verified_sha is a commit this PR introduced (reachable from HEAD, not
#     from the base), so a row copied from older work cannot satisfy it, and
#   - the test's body at verified_sha is byte-identical to its body at HEAD, so
#     a test edited after the revert run needs a fresh run.
# A test whose body is unchanged from the base only needs some row to exist.
#
# Usage: check-revert-evidence.sh [path-to-repo-root]
# Env:   REVERT_BASE  ref the PR is measured against (default origin/main)
set -Eeuo pipefail

root="${1:-.}"
base="${REVERT_BASE:-origin/main}"
cd "$root"

ledger="crates/rqmd-cli/tests/acceptance/revert-ledger.tsv"
# Same fn forms scripts/lint-acceptance-tests.sh accepts: pub, async, indented.
fn_re='^[[:space:]]*(pub[[:space:]]+)?(async[[:space:]]+)?fn[[:space:]]+ac_[0-9]+_'

# body_of <name>: stdin is a Rust source file; prints the named fn from its
# signature line to the first closing brace at the same indent.
body_of() {
  awk -v n="$1" '
    !in_fn && $0 ~ ("^[ \t]*(pub[ \t]+)?(async[ \t]+)?fn[ \t]+" n "\\(") {
      in_fn = 1
      match($0, /^[ \t]*/)
      indent = substr($0, 1, RLENGTH)
    }
    in_fn {
      print
      if ($0 == indent "}") exit
    }'
}

changed="$(git diff --name-only "$base"...HEAD -- 'crates/rqmd-cli/tests/acceptance/*.rs' |
  grep -v '/helpers\.rs$' || true)"
if [[ -z "$changed" ]]; then
  printf 'SKIP:ac-gate:revert-evidence:no-new-or-changed-acs\n'
  exit 0
fi

in_pr="$(git rev-list "$base"..HEAD)"
missing=0

# row_ok <suite> <ac> <file> <fn-name> <needs-fresh-evidence>
row_ok() {
  local suite="$1" ac="$2" file="$3" name="$4" fresh="$5" sha
  while IFS= read -r sha; do
    if [[ "$fresh" -eq 0 ]]; then
      return 0
    fi
    [[ "$sha" =~ ^[0-9a-f]{40}$ ]] || continue
    grep -qxF "$sha" <<< "$in_pr" || continue
    [[ "$(git show "$sha:$file" 2> /dev/null | body_of "$name")" == "$head_body" ]] && return 0
  done < <(awk -F'\t' -v s="$suite" -v a="$ac" '$1 == s && $2 == a { print $3 }' "$ledger")
  return 1
}

while IFS= read -r file; do
  [[ -f "$file" ]] || continue
  suite="$(basename "$file" .rs)"
  while IFS= read -r name; do
    ac="$(sed -E 's/^ac_([0-9]+)_.*/\1/' <<< "$name")"
    head_body="$(body_of "$name" < "$file")"
    base_body="$(git show "$base:$file" 2> /dev/null | body_of "$name" || true)"
    fresh=1
    [[ -n "$base_body" && "$base_body" == "$head_body" ]] && fresh=0
    if ! row_ok "$suite" "$ac" "$file" "$name" "$fresh"; then
      if [[ "$fresh" -eq 0 ]]; then
        printf '::error::revert-evidence: %s::ac_%s has no row in %s\n' "$suite" "$ac" "$ledger" >&2
      else
        printf '::error::revert-evidence: %s::ac_%s changed in this PR but no row in %s has a verified_sha from this PR at which the test body matches HEAD\n' "$suite" "$ac" "$ledger" >&2
      fi
      missing=1
    fi
  done < <(grep -E "$fn_re" "$file" | sed -E 's/^[[:space:]]*(pub[[:space:]]+)?(async[[:space:]]+)?fn[[:space:]]+(ac_[0-9]+_[a-zA-Z0-9_]*).*/\3/')
done <<< "$changed"

if [[ $missing -ne 0 ]]; then
  exit 1
fi
printf 'PASS:ac-gate:revert-evidence\n'
