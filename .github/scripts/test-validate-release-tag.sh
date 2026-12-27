#!/usr/bin/env bash
# Local regression tests for the release-tag validator and workflow entry points.
# Uses only a temporary git repository; never pushes, tags the real repo, or
# touches GitHub Releases.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VALIDATOR="$ROOT/.github/scripts/validate-release-tag.sh"
PASS=0
pass() { PASS=$((PASS + 1)); echo "PASS: $*"; }
fail() { echo "FAIL: $*" >&2; exit 1; }

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
cd "$TMP"
git init -q
git config user.email "test@example.invalid"
git config user.name "ProxyBot Test"
mkdir -p minimal
cat > minimal/Cargo.toml <<'EOF'
[package]
name = "proxybot-min"
version = "2.0.1"
EOF
cat > minimal/Cargo.lock <<'EOF'
version = 4

[[package]]
name = "proxybot-min"
version = "2.0.1"
EOF
git add minimal/Cargo.toml minimal/Cargo.lock
git commit -qm "candidate"
commit_a="$(git rev-parse HEAD)"
git tag -a minimal-v2.0.1 -m "ProxyBot CLI 2.0.1"

output="$(bash "$VALIDATOR" minimal-v2.0.1 minimal/Cargo.toml "$commit_a")"
grep -qx "tag=minimal-v2.0.1" <<<"$output" || fail "missing tag output"
grep -qx "version=2.0.1" <<<"$output" || fail "missing version output"
grep -qx "commit=$commit_a" <<<"$output" || fail "missing commit output"
pass "matching annotated tag resolves to its commit and version"

# A branch carrying the same version but a different commit must fail before
# any build/publish step: passing its HEAD as the checked-out commit is stale.
printf '\n# branch-only change\n' >> minimal/Cargo.toml
git add minimal/Cargo.toml
git commit -qm "branch only change"
commit_b="$(git rev-parse HEAD)"
if output="$(bash "$VALIDATOR" minimal-v2.0.1 minimal/Cargo.toml "$commit_b" 2>&1)"; then
  fail "branch/tag commit mismatch was accepted"
fi
grep -q "differs from tag minimal-v2.0.1 commit" <<<"$output" \
  || fail "unclear mismatch diagnostic: $output"
pass "branch commit differing from tag commit is rejected before build"

git tag -a minimal-v2.0.2 -m "wrong version" "$commit_a"
if output="$(bash "$VALIDATOR" minimal-v2.0.2 minimal/Cargo.toml 2>&1)"; then
  fail "tag version mismatch was accepted"
fi
grep -q "tag version 2.0.2 differs" <<<"$output" || fail "unclear version diagnostic: $output"
pass "tag version differing from Cargo.toml is rejected"

if bash "$VALIDATOR" minimal-v9.9.9 minimal/Cargo.toml >/dev/null 2>&1; then
  fail "missing tag was accepted"
fi
pass "missing tag is rejected"

if bash "$VALIDATOR" v2.0.1 minimal/Cargo.toml >/dev/null 2>&1; then
  fail "malformed tag was accepted"
fi
pass "malformed tag is rejected"

# Tag and manifest agree, but the lockfile is stale.
cat > minimal/Cargo.toml <<'EOF'
[package]
name = "proxybot-min"
version = "2.0.3"
EOF
git add minimal/Cargo.toml
git commit -qm "manifest version differs from lock"
git tag -a minimal-v2.0.3 -m "lock mismatch"
if output="$(bash "$VALIDATOR" minimal-v2.0.3 minimal/Cargo.toml 2>&1)"; then
  fail "Cargo.lock version mismatch was accepted"
fi
grep -q "differs from .*Cargo.lock proxybot-min version" <<<"$output" \
  || fail "unclear lock diagnostic: $output"
pass "Cargo.lock version mismatch is rejected"

cat > minimal/Cargo.toml <<'EOF'
[package]
name = "proxybot-min"
version = "2.0.4"
EOF
rm minimal/Cargo.lock
git add -A
git commit -qm "missing lockfile"
git tag -a minimal-v2.0.4 -m "missing lockfile"
if output="$(bash "$VALIDATOR" minimal-v2.0.4 minimal/Cargo.toml 2>&1)"; then
  fail "missing Cargo.lock was accepted"
fi
grep -q "lockfile not found" <<<"$output" || fail "unclear missing-lock diagnostic: $output"
pass "missing Cargo.lock is rejected"

cat > minimal/Cargo.toml <<'EOF'
[package]
name = "proxybot-min"
version = "2.0.5"
EOF
cat > minimal/Cargo.lock <<'EOF'
version = 4

[[package]]
name = "proxybot-min"
version = "2.0.5"
EOF
git add -A
git commit -qm "lightweight tag candidate"
git tag minimal-v2.0.5
if output="$(bash "$VALIDATOR" minimal-v2.0.5 minimal/Cargo.toml 2>&1)"; then
  fail "lightweight tag was accepted"
fi
grep -q "not an annotated tag" <<<"$output" || fail "unclear annotated-tag diagnostic: $output"
pass "lightweight tag is rejected (annotated release tag required)"

RELEASE="$ROOT/.github/workflows/minimal-release.yml"
TRIAL="$ROOT/.github/workflows/minimal-trial-build.yml"
[[ -f "$RELEASE" && -f "$TRIAL" ]] || fail "release/trial workflows missing"

if grep -q "workflow_dispatch" "$RELEASE"; then
  fail "release workflow still exposes manual dispatch"
fi
grep -q "tags:" "$RELEASE" || fail "release workflow is not tag-triggered"
grep -q "minimal-v\*" "$RELEASE" || fail "release workflow tag filter missing"
grep -q "validate-release-tag.sh" "$RELEASE" || fail "release validation script not used"
grep -q "needs.validate.outputs.commit" "$RELEASE" || fail "release jobs do not bind tag commit"
grep -q "softprops/action-gh-release" "$RELEASE" || fail "release publish step missing"
grep -q "workflow_dispatch" "$TRIAL" || fail "trial workflow is not manual"
grep -q "validate-release-tag.sh" "$TRIAL" || fail "trial workflow does not reuse tag validation"
grep -q "needs.prepare.outputs.commit" "$TRIAL" || fail "trial builds are not bound to resolved commit"
grep -q "contents: read" "$TRIAL" || fail "trial workflow is not read-only"
if grep -Eq "action-gh-release|contents: write|gh release|git push" "$TRIAL"; then
  fail "trial workflow contains a publishing capability"
fi
pass "tag-only release and separate non-publishing trial workflow assertions"

if ! python3 - "$ROOT" <<'PY'
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
ci = (root / ".github/workflows/minimal-ci.yml").read_text()
# RequestPage moved from minimal/src/store.rs to proxybot-core when the
# engine/core split landed (MIN-45/MIN-39); follow the definition so this
# release-workflow guard keeps checking the real paginated contract.
store = "\n".join(
    path.read_text()
    for path in [
        root / "minimal/src/store.rs",
        root / "crates/proxybot-core/src/request.rs",
        root / "crates/proxybot-engine/src/store.rs",
    ]
    if path.is_file()
)
if not re.search(r"pub struct RequestPage\s*\{[^}]*\bpub items:\s*Vec<RequestSummary>", store, re.S):
    raise SystemExit("RequestPage.items contract not found in store/core/engine sources")
if "Invoke-RestMethod 'http://127.0.0.1:18899/api/requests'" not in ci:
    raise SystemExit("Windows smoke no longer queries /api/requests")
if "$requests = Invoke-RestMethod 'http://127.0.0.1:18899/api/requests'" in ci:
    raise SystemExit("Windows smoke still assigns top-level /api/requests response to $requests")
if not re.search(r"\$page\.items\s*\|\s*Where-Object", ci, re.I):
    raise SystemExit("Windows smoke must filter paginated $page.items")
if re.search(r"\$requests\s*\|\s*Where-Object", ci, re.I):
    raise SystemExit("Windows smoke still treats /api/requests as a top-level array")
PY
then
  fail "Windows /api/requests pagination contract guard failed"
fi
pass "Windows smoke reads paginated /api/requests items"

if ! python3 - "$ROOT" <<'PY'
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
for name in ("minimal-release.yml", "minimal-trial-build.yml"):
    text = (root / ".github/workflows" / name).read_text()
    if re.search(r"(?m)^\s*-\s*runner:\s*macos-14\s*$", text):
        raise SystemExit(f"{name} still uses unavailable macos-14 arm64 runner")
    if not re.search(r"(?m)^\s*-\s*runner:\s*macos-latest\s*\n\s*target:\s*aarch64-apple-darwin\b", text):
        raise SystemExit(f"{name} arm64 build must use supported macos-latest runner")
    if not re.search(r"(?m)^\s*-\s*runner:\s*macos-15-intel\s*\n\s*target:\s*x86_64-apple-darwin\b", text):
        raise SystemExit(f"{name} x64 build must keep the tested macos-15-intel runner")
PY
then
  fail "arm64 release/trial runner label guard failed"
fi
pass "arm64 release/trial builds use supported macos-latest runner"

echo "RELEASE-VALIDATION RESULT: PASS=$PASS"
