#!/usr/bin/env bash
# release-state.sh — Tell a fresh release from an interrupted one.
#
# A release run that dies after pushing the tag but before creating the GitHub
# Release leaves a version tag on the commit and no Release. A re-run must finish
# that release, not cut a new version number or end green with nothing published.
#
# Usage:
#   release-state.sh state [REV]   Print three lines for the release at REV
#                                  (default HEAD): the semver tag on REV (or none),
#                                  the semver tag just below it (or none), and the
#                                  state: no-tag, released or release-missing.
#   release-state.sh notes TAG     Print the annotated tag's message without its
#                                  signature: the body the Release was built from.
#
# "released" and "release-missing" are told apart with `gh release view`, so the
# caller needs GH_TOKEN (or a logged-in gh) and, for a non-default repository,
# GH_REPO.
set -Eeuo pipefail

semver='^v[0-9]+\.[0-9]+\.[0-9]+$'

cmd_state() {
  local rev="${1:-HEAD}" tag="" prev="" state="no-tag"
  tag="$(git tag --points-at "$rev" | grep -E "$semver" | sort -V | tail -n1 || true)"
  if [ -n "$tag" ]; then
    prev="$(git tag | grep -E "$semver" | sort -V | grep -B1 -Fx "$tag" | head -n1 || true)"
    [ "$prev" = "$tag" ] && prev=""
    # Only a definite "not found" means the Release is missing; any other
    # failure (auth, network, rate limit) must not start a recovery.
    local err=""
    if err="$(gh release view "$tag" 2>&1 >/dev/null)"; then
      state="released"
    elif grep -qi 'release not found' <<<"$err"; then
      state="release-missing"
    else
      echo "release-state: cannot tell whether $tag has a Release: $err" >&2
      exit 1
    fi
  fi
  printf 'tag=%s\nprev=%s\nstate=%s\n' "$tag" "$prev" "$state"
}

cmd_notes() {
  local tag="${1:?usage: release-state.sh notes TAG}"
  # A tag object is headers, a blank line, then the message and any signature.
  git cat-file tag "$tag" | awk '
    body && /^-----BEGIN PGP SIGNATURE-----$/ { exit }
    body { print }
    !body && $0 == "" { body = 1 }
  '
}

case "${1:-}" in
  state) shift; cmd_state "$@" ;;
  notes) shift; cmd_notes "$@" ;;
  *) echo "usage: release-state.sh state [REV] | notes TAG" >&2; exit 2 ;;
esac
