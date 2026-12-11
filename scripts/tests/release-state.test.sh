#!/usr/bin/env bash
# release-state.test.sh — Offline tests for scripts/release-state.sh.
#
# A throwaway git repository stands in for the checkout and a stub `gh` on PATH
# stands in for the Releases API: it reports a Release for each tag listed in
# $STUB_RELEASES.
#
# Usage: bash scripts/tests/release-state.test.sh
set -Eeuo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
script="${here}/../release-state.sh"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

pass=0
fail=0
ok() { pass=$((pass + 1)); printf 'ok   %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid
export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid

mkdir "$work/bin"
cat > "$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
# Only `gh release view TAG` is stubbed. $STUB_GH_ERROR stands in for an API
# failure other than a missing Release.
[ "$1 $2" = "release view" ] || exit 2
if [ -n "${STUB_GH_ERROR:-}" ]; then
  echo "$STUB_GH_ERROR" >&2
  exit 1
fi
for t in ${STUB_RELEASES:-}; do
  [ "$t" = "$3" ] && exit 0
done
echo "release not found" >&2
exit 1
EOF
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH"

repo="$work/repo"
git init -q "$repo"
cd "$repo"
git commit -q --allow-empty -m base
git tag -a v0.9.0 -m old
git tag -a v0.10.0 -m old
git commit -q --allow-empty -m "feat: next"

state() { STUB_RELEASES="${1:-}" bash "$script" state; }

# 1. No version tag on the commit: a fresh release.
out="$(state)"
if [[ "$out" == *$'tag=\nprev=\nstate=no-tag' ]]; then ok "untagged commit is a fresh release"; else bad "untagged: $out"; fi

# 2. Tag pushed, no Release: the interrupted case. prev is the tag below it by
# version order (v0.10.0, not the lexically larger v0.9.0).
git tag -a v0.11.0 -m "notes body"
out="$(state)"
if [[ "$out" == $'tag=v0.11.0\nprev=v0.10.0\nstate=release-missing' ]]; then ok "tag without a Release is release-missing"; else bad "release-missing: $out"; fi

# 3. Tag and Release both exist: nothing to do.
out="$(state v0.11.0)"
if [[ "$out" == *"state=released" ]]; then ok "tag with a Release is released"; else bad "released: $out"; fi

# 4. A Release for some other tag does not count.
out="$(state v0.10.0)"
if [[ "$out" == *"state=release-missing" ]]; then ok "another tag's Release is ignored"; else bad "other release: $out"; fi

# 5. A tag that is not a plain version does not count.
git tag -d v0.11.0 >/dev/null
git tag -a v0.11.0-rc1 -m rc
git tag -a nightly -m n
out="$(state)"
if [[ "$out" == *"state=no-tag" ]]; then ok "non-version tags are ignored"; else bad "non-version: $out"; fi
git tag -d v0.11.0-rc1 nightly >/dev/null

# 6. First ever release: the tag has no predecessor.
git init -q "$work/first"
out="$(
  cd "$work/first"
  git commit -q --allow-empty -m base
  git tag -a v0.1.0 -m first
  STUB_RELEASES='' bash "$script" state
)"
if [[ "$out" == $'tag=v0.1.0\nprev=\nstate=release-missing' ]]; then ok "first release has an empty prev"; else bad "first: $out"; fi

# 6b. An API error is not a missing Release: fail closed.
(cd "$work/first" && STUB_GH_ERROR='HTTP 502: Bad Gateway' bash "$script" state >/dev/null 2>&1) && failed_open=1 || failed_open=0
if [ "$failed_open" -eq 0 ]; then ok "an API error fails closed"; else bad "an API error was read as a state"; fi

# 7. notes: the tag message comes back, the signature does not.
commit="$(git rev-parse HEAD)"
{
  printf 'object %s\ntype commit\ntag v0.12.0\ntagger t <t@example.invalid> 1700000000 +0000\n\n' "$commit"
  printf '## v0.12.0\n\n- first\n- second\n'
  printf -- '-----BEGIN PGP SIGNATURE-----\n\nAAAA\n-----END PGP SIGNATURE-----\n'
} | git hash-object -t tag -w --stdin > "$work/tagobj"
git update-ref refs/tags/v0.12.0 "$(cat "$work/tagobj")"
got="$(bash "$script" notes v0.12.0)"
want=$'## v0.12.0\n\n- first\n- second'
if [ "$got" = "$want" ]; then ok "notes strips the tag header and signature"; else bad "notes: [$got]"; fi

# 8. A bad subcommand is a usage error.
if bash "$script" bogus 2>/dev/null; then bad "bad subcommand accepted"; else ok "bad subcommand is refused"; fi

printf '\n%s passed, %s failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
