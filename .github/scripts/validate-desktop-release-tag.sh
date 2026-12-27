#!/usr/bin/env bash
# Validate a Desktop Preview/stable release tag.
#
# Usage:
#   validate-desktop-release-tag.sh <tag> [desktop-manifest] [expected-head]
#
# Tags:
#   desktop-vX.Y.Z                 -> stable channel (requires signed/notarized evidence at gate)
#   desktop-vX.Y.Z-preview.N       -> preview channel (explicitly unsigned preview)
#
# The tag must be an annotated tag, resolve to the expected checked-out commit,
# match the package version in desktop/Cargo.toml and desktop/Cargo.lock, and
# must be a desktop-v* tag (minimal-v* is the immutable Lite channel and is
# rejected here). Prints KEY=VALUE lines for $GITHUB_OUTPUT.
set -euo pipefail

usage() {
  echo "usage: $0 <tag> [desktop-manifest] [expected-head]" >&2
}

if [[ $# -lt 1 || $# -gt 3 ]]; then
  usage
  exit 2
fi

tag="$1"
manifest="${2:-desktop/Cargo.toml}"
expected_head="${3:-}"

fail() {
  echo "desktop-release-tag validation failed: $*" >&2
  exit 1
}

if [[ ! "$tag" =~ ^desktop-v([0-9]+\.[0-9]+\.[0-9]+)(-preview\.([1-9][0-9]*))?$ ]]; then
  if [[ "$tag" == minimal-* ]]; then
    fail "invalid desktop tag '$tag': minimal-v* is the Lite channel; Desktop must use desktop-vX.Y.Z[-preview.N]"
  fi
  fail "invalid desktop tag '$tag' (expected desktop-vX.Y.Z or desktop-vX.Y.Z-preview.N)"
fi
version="${BASH_REMATCH[1]}"
if [[ -n "${BASH_REMATCH[3]:-}" ]]; then
  channel="preview"
  preview_number="${BASH_REMATCH[3]}"
else
  channel="stable"
  preview_number=""
fi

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

[[ -f "$manifest" ]] || fail "desktop manifest not found: $manifest"
manifest_info="$(python3 - "$manifest" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as handle:
    data = tomllib.load(handle)
package = data.get("package") or {}
name = package.get("name")
version = package.get("version")
if not name or not version:
    raise SystemExit("desktop manifest missing package.name or package.version")
print(f"{name}\t{version}")
PY
)" || fail "cannot read package.name/package.version from $manifest"
package_name="${manifest_info%%$'\t'*}"
manifest_version="${manifest_info#*$'\t'}"
if [[ "$version" != "$manifest_version" ]]; then
  fail "tag version $version differs from desktop manifest package.version $manifest_version"
fi

lock="$(dirname "$manifest")/Cargo.lock"
[[ -f "$lock" ]] || fail "desktop lockfile not found: $lock"
lock_version="$(python3 - "$lock" "$package_name" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as handle:
    data = tomllib.load(handle)
name = sys.argv[2]
matches = [p for p in data.get("package", []) if p.get("name") == name]
if len(matches) != 1:
    raise SystemExit(f"expected exactly one {name} package in Cargo.lock")
print(matches[0].get("version", ""))
PY
)" || fail "cannot read $package_name version from $lock"
if [[ "$version" != "$lock_version" ]]; then
  fail "tag version $version differs from Cargo.lock $package_name version $lock_version"
fi

# Historical Lite tag/commit mapping is intentionally not consulted or moved;
# this validator only accepts the independent desktop channel.
printf 'tag=%s\nversion=%s\nchannel=%s\npreview_number=%s\ncommit=%s\npackage_name=%s\n' \
  "$tag" "$version" "$channel" "$preview_number" "$commit" "$package_name"
