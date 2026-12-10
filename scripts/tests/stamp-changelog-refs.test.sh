#!/usr/bin/env bash
# stamp-changelog-refs.test.sh — Offline tests for scripts/stamp-changelog-refs.sh.
#
# A throwaway git repository stands in for the checkout. Commit subjects carry no
# "(#N)" suffix, so the script never calls gh.
#
# Usage: bash scripts/tests/stamp-changelog-refs.test.sh
set -Eeuo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
script="${here}/../stamp-changelog-refs.sh"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

pass=0
fail=0
ok() { pass=$((pass + 1)); printf 'ok   %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid
export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
export REPO_SLUG=o/r

repo="$work/repo"
git init -q "$repo"
(
  cd "$repo"
  git commit -q --allow-empty -m base && git tag v0.0.1
  for i in 1 2 3 4 5 6 7; do
    git commit -q --allow-empty -m "fix(scope$i): change $i"
  done
)

fresh_changelog() {
  cat > "$repo/CHANGELOG.md" <<'EOF'
# Changelog

## [Unreleased]

## [0.0.2] - 2026-01-01

### Fixed
- `scope3` matched bullet.
- A bullet with no scope token.
- Already stamped ([`abc1234`](https://github.com/o/r/commit/abc1234)).
- Already ranged ([`v0.0.1...abc1234`](https://github.com/o/r/compare/v0.0.1...abc1234)).

## [0.0.1] - 2025-12-01

### Fixed
- Older bullet.
EOF
}

run_stamp() {
  (cd "$repo" && STAMP_HEAD_REF=HEAD "$@" bash "$script" 0.0.2 2>"$work/stderr")
}

# 1. Over the cap: an unmatched bullet gets one compare link, not seven commit refs.
fresh_changelog
run_stamp env STAMP_MAX_FALLBACK_REFS=5
line="$(grep -F 'A bullet with no scope token.' "$repo/CHANGELOG.md")"
head_short="$(git -C "$repo" rev-parse --short HEAD)"
if [[ "$line" == *"/compare/v0.0.1...${head_short}"* && "$line" != *"/commit/"* ]]; then
  ok "fallback over the cap stamps one compare link"
else
  bad "fallback over the cap: $line"
fi

# 2. A scope match still gets its own commit ref.
line="$(grep -F 'matched bullet.' "$repo/CHANGELOG.md")"
if [[ "$line" == *"/commit/"* && "$line" != *"/compare/"* ]]; then
  ok "unique scope match keeps its commit ref"
else
  bad "scope match: $line"
fi

# 3. The unmatched bullet is still reported for review.
if grep -q 'REVIEW: v0.0.2: - A bullet with no scope token.' "$work/stderr"; then
  ok "unmatched bullet is reported for review"
else
  bad "REVIEW line missing: $(cat "$work/stderr")"
fi

# 4. Running again changes nothing (compare-stamped and commit-stamped bullets are left alone).
cp "$repo/CHANGELOG.md" "$work/once.md"
run_stamp env STAMP_MAX_FALLBACK_REFS=5
if cmp -s "$work/once.md" "$repo/CHANGELOG.md"; then
  ok "second run is idempotent"
else
  bad "second run changed the changelog"
fi

# 5. Under the cap: every commit ref is listed, as before.
fresh_changelog
run_stamp env STAMP_MAX_FALLBACK_REFS=20
line="$(grep -F 'A bullet with no scope token.' "$repo/CHANGELOG.md")"
count="$(grep -o '/commit/' <<<"$line" | wc -l | tr -d ' ')"
if [[ "$count" == 7 && "$line" != *"/compare/"* ]]; then
  ok "fallback under the cap lists every commit"
else
  bad "fallback under the cap: count=$count"
fi

# 6. A non-numeric cap is refused.
fresh_changelog
if (cd "$repo" && STAMP_HEAD_REF=HEAD STAMP_MAX_FALLBACK_REFS=many bash "$script" 0.0.2 2>"$work/err6"); then
  bad "non-numeric cap was accepted"
else
  grep -q 'must be a number' "$work/err6" && ok "non-numeric cap is refused" || bad "cap error text: $(cat "$work/err6")"
fi

printf '\n%s passed, %s failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
