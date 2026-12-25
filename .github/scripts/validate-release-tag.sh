#!/usr/bin/env bash
# Resolve and validate a minimal CLI release tag.
#
# Usage:
#   validate-release-tag.sh <tag> [manifest] [expected-head]
#
# Prints KEY=VALUE lines suitable for $GITHUB_OUTPUT:
#   tag=minimal-vX.Y.Z
#   version=X.Y.Z
#   commit=<full 40-character commit SHA>
#
# Any failure exits non-zero before a build/publish job can start. The tag is
# resolved to its commit (handling annotated tags via ^{commit}), the optional
# expected checkout commit must equal that commit, and Cargo.toml/Cargo.lock
# must agree with the tag version.
set -euo pipefail

usage() {
  echo "usage: $0 <tag> [manifest] [expected-head]" >&2
}

if [[ $# -lt 1 || $# -gt 3 ]]; then
  usage
  exit 2
fi

tag="$1"
manifest="${2:-minimal/Cargo.toml}"
expected_head="${3:-}"

fail() {
  echo "release-tag validation failed: $*" >&2
  exit 1
}

if [[ ! "$tag" =~ ^minimal-v([0-9]+\.[0-9]+\.[0-9]+)$ ]]; then
  fail "invalid tag '$tag' (expected minimal-vX.Y.Z)"
fi
version="${BASH_REMATCH[1]}"

git rev-parse --git-dir >/dev/null 2>&1 || fail "not inside a git checkout"
git rev-parse -q --verify "refs/tags/$tag" >/dev/null \
  || fail "tag refs/tags/$tag does not exist; fetch tags first"
tag_type="$(git cat-file -t "refs/tags/$tag")" \
  || fail "cannot inspect refs/tags/$tag"
[[ "$tag_type" == "tag" ]] \
  || fail "refs/tags/$tag is not an annotated tag (got $tag_type)"
commit="$(git rev-parse --verify "refs/tags/$tag^{commit}")" \
  || fail "cannot resolve refs/tags/$tag^{commit}"
[[ "$commit" =~ ^[0-9a-f]{40}$ ]] || fail "resolved commit '$commit' is not a full SHA"

if [[ -n "$expected_head" ]]; then
  head="$(git rev-parse --verify "${expected_head}^{commit}")" \
    || fail "cannot resolve expected head '$expected_head'"
  if [[ "$head" != "$commit" ]]; then
    fail "checked-out commit $head differs from tag $tag commit $commit"
  fi
fi

[[ -f "$manifest" ]] || fail "manifest not found: $manifest"
manifest_version="$(python3 - "$manifest" <<'PY'
import sys
import tomllib

with open(sys.argv[1], "rb") as handle:
    data = tomllib.load(handle)
print(data["package"]["version"])
PY
)" || fail "cannot read package.version from $manifest"
if [[ "$version" != "$manifest_version" ]]; then
  fail "tag version $version differs from $manifest version $manifest_version"
fi

lock="$(dirname "$manifest")/Cargo.lock"
[[ -f "$lock" ]] || fail "lockfile not found: $lock"
lock_version="$(python3 - "$lock" <<'PY'
import sys
import tomllib

with open(sys.argv[1], "rb") as handle:
    data = tomllib.load(handle)
matches = [p for p in data.get("package", []) if p.get("name") == "proxybot-min"]
if len(matches) != 1:
    raise SystemExit("expected exactly one proxybot-min package in Cargo.lock")
print(matches[0]["version"])
PY
)" || fail "cannot read proxybot-min version from $lock"
if [[ "$version" != "$lock_version" ]]; then
  fail "tag version $version differs from $lock proxybot-min version $lock_version"
fi

printf 'tag=%s\nversion=%s\ncommit=%s\n' "$tag" "$version" "$commit"
