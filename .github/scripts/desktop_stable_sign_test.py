#!/usr/bin/env python3
"""D6-K fake-tool negative/positive tests for Desktop stable signing.

Fake security/codesign/xcrun/stapler/spctl/ditto tools only; never contacts
Apple, never reads real secrets, never signs/notarizes/publishes real artifacts.
Covers missing creds/tools, codesign failures, notary Rejected/timeout/invalid,
stapler/spctl failures, bundle/tag/version/commit/checksum mismatches, forged/
stale/boolean-only receipts, unsigned Preview-as-stable rejection, secret leaks,
temp keychain cleanup and final archive/manifest/receipt binding.
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import pathlib
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SIGN_SCRIPT = ROOT / ".github/scripts/desktop_stable_sign.py"
INVENTORY = ROOT / ".github/scripts/desktop_release_inventory.py"
PACKAGE = ROOT / ".github/scripts/desktop_release_package.py"
BUNDLE_NAME = "ProxyBot.app"
BUNDLE_ID = "com.proxybot.desktop"

FAKE_SECURITY = r'''#!/usr/bin/env python3
import os, pathlib, sys
args = sys.argv[1:]
op = args[0] if args else ""
log = os.environ.get("FAKE_SECURITY_LOG")
if log and op:
    with open(log, "a") as f:
        f.write(op + "\n")
if op == "create-keychain":
    path = pathlib.Path(args[-1]); path.parent.mkdir(parents=True, exist_ok=True); path.write_text("fake-keychain\n")
elif op == "delete-keychain":
    try: pathlib.Path(args[-1]).unlink()
    except OSError: pass
elif op == "find-identity":
    if os.environ.get("FAKE_SECURITY_LEAK") == "1":
        print(os.environ.get("DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD", ""), file=sys.stderr)
    if os.environ.get("FAKE_SECURITY_NO_IDENTITY") != "1":
        print('  1) 0123456789ABCDEF "Developer ID Application: ProxyBot Fake (FAKE123456)"')
        print("     1 valid identities found")
    else:
        print("     0 valid identities found")
elif op == "import":
    if not pathlib.Path(args[-1]).exists() and not any("-k" in a for a in args):
        sys.exit(1)
elif op == "set-key-partition-list":
    pass
sys.exit(0)
'''

FAKE_CODESIGN = r'''#!/usr/bin/env python3
import os, pathlib, sys
args = sys.argv[1:]
mode = os.environ.get("FAKE_CODESIGN_MODE", "success")
path = pathlib.Path(args[-1]) if args else pathlib.Path("")
def leak():
    if os.environ.get("FAKE_CODESIGN_LEAK") == "1":
        print(os.environ.get("DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD", ""), file=sys.stderr)
if "--sign" in args:
    if mode == "sign-fail":
        sys.exit(1)
    leak()
    if path.is_dir():
        sig = path / "Contents/_CodeSignature"
        sig.mkdir(parents=True, exist_ok=True)
        (sig / "CodeResources").write_text("fake CodeResources\n")
    sys.exit(0)
if "--verify" in args:
    if mode == "verify-fail":
        sys.exit(1)
    leak()
    print("ProxyBot.app: valid on disk", file=sys.stderr)
    print("ProxyBot.app: satisfies its Designated Requirement", file=sys.stderr)
    sys.exit(0)
if "-d" in args:
    if mode == "inspect-fail":
        sys.exit(1)
    leak()
    authority = "Apple Development: Wrong Identity (BAD000)" if mode == "wrong-authority" else "Developer ID Application: ProxyBot Fake (FAKE123456)"
    flags = "flags=0x0(none)" if mode == "missing-runtime" else "flags=0x10000(runtime)"
    lines = [
        f"Executable={path}/Contents/MacOS/ProxyBot",
        "Identifier=com.proxybot.desktop",
        "Format=app bundle with Mach-O thin (arm64)",
        "CodeDirectory v=20500 size=100 flags=0x10000 hashes=1 location=embedded",
        f"Authority={authority}",
        "Authority=Developer ID Certification Authority",
        "Authority=Apple Root CA",
    ]
    if mode != "missing-timestamp":
        lines.append("Timestamp=Dec 27, 2026 at 12:00:00")
    lines.append("TeamIdentifier=not set" if mode == "missing-team" else "TeamIdentifier=FAKE123456")
    lines += ["Sealed Resources version=2 rules=13 files=1", "Internal requirements count=1 size=10", flags]
    print("\n".join(lines), file=sys.stderr)
    sys.exit(0)
sys.exit(0)
'''

FAKE_XCRUN = r'''#!/usr/bin/env python3
import os, sys, time
args = sys.argv[1:]
if len(args) >= 1 and args[0] == "notarytool":
    mode = os.environ.get("FAKE_NOTARY_MODE", "success")
    if mode == "timeout":
        time.sleep(10)
        sys.exit(0)
    if mode == "nonzero":
        sys.exit(1)
    if "--wait" not in args or "--output-format" not in args:
        print("missing --wait/--output-format", file=sys.stderr)
        sys.exit(2)
    if os.environ.get("FAKE_NOTARY_LEAK") == "1":
        print(os.environ.get("DESKTOP_APPLE_NOTARY_KEY_P8_BASE64", ""), file=sys.stderr)
        sys.exit(0)
    if mode == "invalid-json":
        print("not json")
    elif mode == "rejected":
        print('{"id":"fake-submission-rejected","status":"Rejected","message":"Invalid signature"}')
    elif mode == "missing-id":
        print('{"status":"Accepted","message":"no id"}')
    else:
        print('{"id":"fake-notary-submission-0001","status":"Accepted","message":"Processing complete"}')
    sys.exit(0)
if len(args) >= 2 and args[0] == "stapler":
    sub = args[1]
    mode = os.environ.get("FAKE_STAPLER_MODE", "success")
    if os.environ.get("FAKE_STAPLER_LEAK") == "1":
        print(os.environ.get("DESKTOP_MACOS_KEYCHAIN_PASSWORD", ""), file=sys.stderr)
        sys.exit(0)
    if sub == "staple":
        if mode == "staple-fail":
            sys.exit(1)
        print("The staple and validate action worked!")
        sys.exit(0)
    if sub == "validate":
        if mode == "validate-fail":
            sys.exit(1)
        if mode == "empty-validate":
            sys.exit(0)
        print("The validate action worked!")
        sys.exit(0)
sys.exit(0)
'''

FAKE_SPCTL = r'''#!/usr/bin/env python3
import os, sys
mode = os.environ.get("FAKE_SPCTL_MODE", "success")
if os.environ.get("FAKE_SPCTL_LEAK") == "1":
    print(os.environ.get("DESKTOP_APPLE_NOTARY_KEY_ID", ""), file=sys.stderr)
    sys.exit(0)
if mode == "reject":
    print("ProxyBot.app: rejected", file=sys.stderr)
    sys.exit(3)
if mode == "nonzero":
    sys.exit(1)
if "--assess" not in sys.argv or "--type" not in sys.argv:
    sys.exit(2)
print("ProxyBot.app: accepted", file=sys.stderr)
print("source=Notarized Developer ID", file=sys.stderr)
sys.exit(0)
'''

FAKE_DITTO = r'''#!/usr/bin/env python3
import pathlib, sys
args = sys.argv[1:]
if not args:
    sys.exit(1)
pathlib.Path(args[-1]).write_bytes(b"fake-notarization-zip")
sys.exit(0)
'''


class TestFailure(Exception):
    pass


def require(cond: bool, msg: str) -> None:
    if not cond:
        raise TestFailure(msg)


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_fakebin(path: Path, scripts: dict[str, str]) -> None:
    path.mkdir(parents=True, exist_ok=True)
    for name, content in scripts.items():
        target = path / name
        target.write_text(content, encoding="utf-8")
        target.chmod(0o755)


def run(cmd: list[str], env: dict[str, str], timeout: int = 180) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True,
                          encoding="utf-8", errors="replace", timeout=timeout, check=False)


def make_env(fakebin: Path, scratch: Path, *, creds: bool = True, extra: dict[str, str] | None = None) -> dict[str, str]:
    env = {
        k: v for k, v in os.environ.items()
        if not k.startswith(("DESKTOP_", "PB2_", "PROXYBOT_"))
        and k not in {"FAKE_CODESIGN_MODE", "FAKE_CODESIGN_LEAK", "FAKE_NOTARY_MODE", "FAKE_NOTARY_LEAK",
                      "FAKE_STAPLER_MODE", "FAKE_STAPLER_LEAK", "FAKE_SPCTL_MODE", "FAKE_SPCTL_LEAK",
                      "FAKE_SECURITY_LEAK", "FAKE_SECURITY_NO_IDENTITY"}
    }
    env["PATH"] = f"{fakebin}:{os.environ.get('PATH', '')}"
    env["TMPDIR"] = str(scratch)
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    if creds:
        env.update({
            "DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64": base64.b64encode(b"FAKE_SECRET_P12_BYTES").decode(),
            "DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD": "FAKE_SECRET_P12_PASSWORD_VALUE",
            "DESKTOP_MACOS_KEYCHAIN_PASSWORD": "FAKE_SECRET_KEYCHAIN_PASSWORD_VALUE",
            "DESKTOP_APPLE_NOTARY_KEY_ID": "FAKE_KEY_ID_VALUE",
            "DESKTOP_APPLE_NOTARY_ISSUER_ID": "FAKE_ISSUER_ID_VALUE",
            "DESKTOP_APPLE_NOTARY_KEY_P8_BASE64": base64.b64encode(b"FAKE_SECRET_P8_BYTES").decode(),
        })
    if extra:
        env.update(extra)
    return env


SECRET_VALUES = [
    base64.b64encode(b"FAKE_SECRET_P12_BYTES").decode(),
    "FAKE_SECRET_P12_PASSWORD_VALUE",
    "FAKE_SECRET_KEYCHAIN_PASSWORD_VALUE",
    "FAKE_KEY_ID_VALUE",
    "FAKE_ISSUER_ID_VALUE",
    base64.b64encode(b"FAKE_SECRET_P8_BYTES").decode(),
]


def assert_no_secrets(text: str, label: str) -> None:
    for secret in SECRET_VALUES:
        require(secret not in text, f"secret leaked in {label}")


def assert_clean_scratch(scratch: Path, output_parent: Path, label: str) -> None:
    leftovers = [p.name for p in scratch.glob("proxybot-stable-*")] if scratch.is_dir() else []
    require(not leftovers, f"{label}: signing temp leaked: {leftovers}")
    stage_left = [p.name for p in output_parent.glob(".desktop-stable-stage-*")] if output_parent.is_dir() else []
    require(not stage_left, f"{label}: final staging dir leaked: {stage_left}")
    keychains = list(scratch.rglob("*.keychain-db")) if scratch.is_dir() else []
    require(not keychains, f"{label}: temporary keychain leaked: {keychains}")


def main() -> int:
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    tmp = Path(tempfile.mkdtemp(prefix="d6k-test-"))
    results: list[dict] = []
    started = time.time()
    try:
        fakebin = tmp / "fakebin"
        write_fakebin(fakebin, {
            "security": FAKE_SECURITY,
            "codesign": FAKE_CODESIGN,
            "xcrun": FAKE_XCRUN,
            "spctl": FAKE_SPCTL,
            "ditto": FAKE_DITTO,
        })
        fakebin_missing_tool = tmp / "fakebin-missing-spctl"
        write_fakebin(fakebin_missing_tool, {
            "security": FAKE_SECURITY,
            "codesign": FAKE_CODESIGN,
            "xcrun": FAKE_XCRUN,
            "ditto": FAKE_DITTO,
        })
        for name in ("python3",):
            os.symlink(sys.executable, fakebin_missing_tool / name)
        # Real inventory bundle (read-only) for staging; current main has one UNKNOWN and
        # license bundle integrity still verifies (script does not bypass --require-clear).
        inv_dir = tmp / "inventory"
        inv_env = make_env(fakebin, tmp / "scratch-inv", creds=False)
        (tmp / "scratch-inv").mkdir(parents=True, exist_ok=True)
        inv_proc = run([sys.executable, str(INVENTORY), "--output-dir", str(inv_dir)], inv_env, timeout=300)
        require(inv_proc.returncode == 0, f"inventory generation failed: {inv_proc.stderr[-500:]}")
        # Synthetic thin arm64 MH_EXECUTE fixture (fake tools only; never launched).
        binary = tmp / "fake-arm64-binary"
        import struct
        binary.write_bytes(struct.pack("<IiiIIIII", 0xFEEDFACF, 0x0100000C, 0, 2, 0, 0, 0, 0))
        binary.chmod(0o755)
        commit = "0123456789abcdef0123456789abcdef01234567"
        tag = "desktop-v0.0.1"
        version = "0.0.1"

        def record(name: str, passed: bool, detail: str = "") -> None:
            results.append({"name": name, "passed": passed, "detail": detail})
            require(passed, f"{name}: {detail}")

        def base_extra(scratch: Path) -> dict[str, str]:
            log = scratch / "security.log"
            return {"FAKE_SECURITY_LOG": str(log)}

        def sign_case(name: str, *, extra_env: dict[str, str] | None = None, creds: bool = True,
                      path_fakebin: Path = fakebin, timeout: int = 180,
                      expect_ok: bool = False) -> tuple[Path, Path, subprocess.CompletedProcess, dict[str, str]]:
            scratch = tmp / f"scratch-{name}"
            scratch.mkdir(parents=True, exist_ok=True)
            out_parent = tmp / f"out-parent-{name}"
            out_parent.mkdir(parents=True, exist_ok=True)
            out_dir = out_parent / "stable-dist"
            env = make_env(path_fakebin, scratch, creds=creds, extra={**base_extra(scratch), **(extra_env or {})})
            if path_fakebin == fakebin_missing_tool:
                env["PATH"] = str(path_fakebin)
            proc = run([sys.executable, str(SIGN_SCRIPT), "sign",
                        "--binary", str(binary), "--inventory-dir", str(inv_dir),
                        "--tag", tag, "--version", version, "--commit", commit,
                        "--output-dir", str(out_dir), "--notary-timeout-seconds", "1"], env, timeout=timeout)
            return scratch, out_dir, proc, env

        def expect_sign_failure(name: str, needle: str, **kwargs) -> None:
            scratch, out_dir, proc, env = sign_case(name, **kwargs)
            require(proc.returncode != 0, f"{name}: sign unexpectedly succeeded")
            out_text = proc.stdout + proc.stderr
            assert_no_secrets(out_text, name)
            require(needle.lower() in proc.stderr.lower(), f"{name}: diagnostic missing {needle!r}: {proc.stderr.strip()}")
            assert_clean_scratch(scratch, out_dir.parent, name)
            # No final stable distribution should be created on failure.
            require(not out_dir.exists() or not any(out_dir.iterdir()), f"{name}: partial output left")
            # Temporary keychain delete call should run when keychain was created.
            log = scratch / "security.log"
            if log.exists():
                require("delete-keychain" in log.read_text(encoding="utf-8"), f"{name}: keychain delete not called")
            record(name, True, proc.stderr.strip())

        # 1. Successful fake-tool signing -> final stable artifact/verify.
        scratch, out_dir, proc, env = sign_case("success")
        require(proc.returncode == 0, f"success sign failed: {proc.stderr[-800:]}")
        assert_no_secrets(proc.stdout + proc.stderr, "success")
        require(out_dir.is_dir(), "success output dir missing")
        manifest = json.loads((out_dir / "release-manifest.json").read_text(encoding="utf-8"))
        receipt = json.loads((out_dir / "stable-signing-receipt.json").read_text(encoding="utf-8"))
        archive_name = manifest["archive"]["name"]
        archive = out_dir / archive_name
        require(archive_name == "proxybot-desktop-0.0.1-stable-macos-arm64.tar.gz",
                f"stable archive name wrong: {archive_name}")
        require(manifest["release"]["channel"] == "stable" and manifest["release"]["preview"] is False,
                "stable manifest release channel/preview wrong")
        require(manifest["signing"]["receipt"] == "stable-signing-receipt.json", "receipt path missing")
        require(receipt["artifact"]["sha256"] == sha256_file(archive), "receipt not bound to final archive sha")
        require(receipt["artifact"]["bytes"] == archive.stat().st_size, "receipt archive bytes mismatch")
        require(receipt["tools"]["notarytool"]["parsed"]["status"] == "Accepted", "fake notary status not recorded")
        require("ProxyBot.app/Contents/_CodeSignature/CodeResources" in
                {r["path"] for r in manifest["files"]}, "signed CodeResources not recorded in manifest")
        require("UNSIGNED PREVIEW" not in (out_dir / "RELEASE-STATUS.txt").read_text(encoding="utf-8"),
                "stable status claims unsigned preview")
        log_text = (scratch / "security.log").read_text(encoding="utf-8")
        require("delete-keychain" in log_text, "success: temp keychain not deleted")
        assert_clean_scratch(scratch, out_dir.parent, "success")
        verify_env = make_env(fakebin, scratch, creds=False)
        vproc = run([sys.executable, str(SIGN_SCRIPT), "verify", "--artifact-dir", str(out_dir),
                     "--tag", tag, "--version", version, "--commit", commit,
                     "--expected-sha256", receipt["artifact"]["sha256"]], verify_env)
        require(vproc.returncode == 0, f"success verify failed: {vproc.stderr[-800:]}")
        require("DESKTOP_STABLE_VERIFY: PASS" in vproc.stdout, "verify pass marker missing")
        record("fake-sign-and-verify-success", True,
               f"archive={archive_name} receipt_sha256={manifest['signing']['receiptSha256']}")

        # 2. Missing credentials/tools.
        missing_cred_env = dict(env)
        missing_cred_env.pop("DESKTOP_APPLE_NOTARY_ISSUER_ID", None)
        scratch_mc = tmp / "scratch-missing-cred"; scratch_mc.mkdir()
        out_mc = tmp / "out-parent-missing-cred"; out_mc.mkdir()
        mc = run([sys.executable, str(SIGN_SCRIPT), "sign", "--binary", str(binary),
                  "--inventory-dir", str(inv_dir), "--tag", tag, "--version", version,
                  "--commit", commit, "--output-dir", str(out_mc / "dist")], missing_cred_env)
        require(mc.returncode != 0 and "missing required Apple" in mc.stderr, "missing credential accepted")
        assert_no_secrets(mc.stdout + mc.stderr, "missing-cred")
        assert_clean_scratch(scratch_mc, out_mc, "missing-cred")
        record("missing-credentials-rejected", True, mc.stderr.strip())
        expect_sign_failure("missing-tool", "missing required macOS signing", path_fakebin=fakebin_missing_tool)

        # 3. codesign failures.
        for case, needle in [
            ("codesign-sign-fail", "codesign sign failed"),
            ("codesign-verify-fail", "codesign verify failed"),
            ("codesign-wrong-authority", "Developer ID Application"),
            ("codesign-missing-runtime", "hardened runtime"),
            ("codesign-missing-timestamp", "Timestamp"),
            ("codesign-missing-team", "TeamIdentifier"),
        ]:
            mode = case.removeprefix("codesign-")
            expect_sign_failure(case, needle, extra_env={"FAKE_CODESIGN_MODE": mode})

        # 4. notarytool failures/timeout.
        for case, mode, needle in [
            ("notary-rejected", "rejected", "not Accepted"),
            ("notary-nonzero", "nonzero", "notarytool submit"),
            ("notary-invalid-json", "invalid-json", "not valid JSON"),
            ("notary-missing-id", "missing-id", "submission id"),
            ("notary-timeout", "timeout", "timed out"),
        ]:
            started_case = time.time()
            expect_sign_failure(case, needle, extra_env={"FAKE_NOTARY_MODE": mode})
            require(time.time() - started_case < 8, f"{case}: timeout not enforced promptly")

        # 5. stapler and spctl failures.
        expect_sign_failure("stapler-staple-fail", "stapler staple failed", extra_env={"FAKE_STAPLER_MODE": "staple-fail"})
        expect_sign_failure("stapler-validate-fail", "stapler validate failed", extra_env={"FAKE_STAPLER_MODE": "validate-fail"})
        expect_sign_failure("stapler-empty-validate", "produced no tool output", extra_env={"FAKE_STAPLER_MODE": "empty-validate"})
        expect_sign_failure("spctl-reject", "spctl Gatekeeper", extra_env={"FAKE_SPCTL_MODE": "reject"})
        expect_sign_failure("spctl-nonzero", "spctl Gatekeeper", extra_env={"FAKE_SPCTL_MODE": "nonzero"})

        # 6. secret leaks in tool outputs are rejected and never written to outputs.
        for case, extra_env in [
            ("secret-leak-codesign", {"FAKE_CODESIGN_LEAK": "1"}),
            ("secret-leak-notary", {"FAKE_NOTARY_MODE": "success", "FAKE_NOTARY_LEAK": "1"}),
            ("secret-leak-stapler", {"FAKE_STAPLER_LEAK": "1"}),
            ("secret-leak-spctl", {"FAKE_SPCTL_LEAK": "1"}),
            ("secret-leak-security", {"FAKE_SECURITY_LEAK": "1"}),
        ]:
            expect_sign_failure(case, "secret material", extra_env=extra_env)

        # 7. Invalid sign inputs: preview tag, version mismatch, bad commit, wrong binary arch.
        scratch_bad = tmp / "scratch-bad-inputs"; scratch_bad.mkdir()
        env_bad = make_env(fakebin, scratch_bad)
        def sign_bad(label: str, extra_args: list[str], needle: str) -> None:
            out = tmp / f"out-bad-{label}"
            out.mkdir()
            p = run([sys.executable, str(SIGN_SCRIPT), "sign", "--binary", str(binary),
                     "--inventory-dir", str(inv_dir), "--tag", tag, "--version", version,
                     "--commit", commit, "--output-dir", str(out / "dist"), *extra_args], env_bad)
            require(p.returncode != 0 and needle.lower() in p.stderr.lower(),
                    f"{label}: expected rejection containing {needle!r}, got {p.stderr}")
            assert_no_secrets(p.stdout + p.stderr, label)
            assert_clean_scratch(scratch_bad, out, label)
        sign_bad("sign-preview-tag", ["--tag", "desktop-v0.0.1-preview.1"], "preview tags rejected")
        sign_bad("sign-version-mismatch", ["--version", "9.9.9"], "tag version")
        sign_bad("sign-bad-commit", ["--commit", "not-a-sha"], "40-character")
        x64 = tmp / "fake-x64-binary"
        x64.write_bytes(struct.pack("<IiiIIIII", 0xFEEDFACF, 0x01000007, 0, 2, 0, 0, 0, 0))
        sign_bad("sign-wrong-arch", ["--binary", str(x64)], "not arm64")
        record("invalid-sign-inputs-rejected", True, "preview tag/version/commit/arch")

        # 8. Verify mismatches: tag/version/commit/bundle/checksum/icon.
        def verify_copy(label: str, mutate, extra_args: list[str] | None = None,
                        env_overrides: dict[str, str] | None = None) -> subprocess.CompletedProcess:
            dst = tmp / f"verify-{label}"
            shutil.copytree(out_dir, dst)
            mutate(dst)
            v_env = make_env(fakebin, tmp / f"scratch-v-{label}", creds=False, extra=env_overrides or {})
            (tmp / f"scratch-v-{label}").mkdir(parents=True, exist_ok=True)
            proc = run([sys.executable, str(SIGN_SCRIPT), "verify", "--artifact-dir", str(dst),
                        "--tag", tag, "--version", version, "--commit", commit, *(extra_args or [])], v_env)
            assert_no_secrets(proc.stdout + proc.stderr, label)
            return proc

        def expect_verify_fail(label: str, needle: str, mutate, extra_args=None) -> None:
            p = verify_copy(label, mutate, extra_args)
            require(p.returncode != 0 and needle.lower() in p.stderr.lower(),
                    f"{label}: expected rejection containing {needle!r}, got {p.stderr.strip()}")
            record(label, True, p.stderr.strip())
        expect_verify_fail("verify-tag-mismatch", "tag", lambda d: None,
                           ["--tag", "desktop-v0.0.2"])
        expect_verify_fail("verify-version-mismatch", "version", lambda d: None,
                           ["--version", "0.0.2"])
        expect_verify_fail("verify-commit-mismatch", "commit", lambda d: None,
                           ["--commit", "f" * 40])
        expect_verify_fail("verify-expected-sha-mismatch", "checksum mismatch", lambda d: None,
                           ["--expected-sha256", "0" * 64])
        def mutate_manifest(d: Path, fn) -> None:
            p = d / "release-manifest.json"
            m = json.loads(p.read_text(encoding="utf-8")); fn(m)
            p.write_text(json.dumps(m, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        expect_verify_fail("verify-bundle-mismatch", "bundle identity",
                           lambda d: mutate_manifest(d, lambda m: m["bundle"].__setitem__("bundleId", "com.example.wrong")))
        expect_verify_fail("verify-checksum-sidecar-tamper", "checksum mismatch",
                           lambda d: (d / f"{archive_name}.sha256").write_text("0" * 64 + f"  {archive_name}\n", encoding="utf-8"))
        expect_verify_fail("verify-icon-manifest-mismatch", "icon hash",
                           lambda d: mutate_manifest(d, lambda m: m["icon"].__setitem__("sha256", "0" * 64)))
        expect_verify_fail("verify-file-record-tamper", "checksum mismatch",
                           lambda d: mutate_manifest(d, lambda m: m["files"][0].__setitem__("sha256", "0" * 64)))
        def tamper_archive(d: Path) -> None:
            (d / archive_name).write_bytes((d / archive_name).read_bytes() + b"x")
        expect_verify_fail("verify-archive-tamper", "checksum mismatch", tamper_archive)

        # 9. Forged / stale / boolean-only receipt and unsigned Preview-as-stable rejection.
        def boolean_receipt(d: Path) -> None:
            forged = {
                "schemaVersion": 1, "channel": "stable", "tag": tag, "version": version, "commit": commit,
                "developerId": True, "hardenedRuntime": True, "codesignVerified": True,
                "notarizationStatus": "Accepted", "staplerValidated": True, "gatekeeperAccepted": True,
            }
            raw = (json.dumps(forged, indent=2, sort_keys=True) + "\n").encode()
            (d / "stable-signing-receipt.json").write_bytes(raw)
            mutate_manifest(d, lambda m: m["signing"].__setitem__("receiptSha256", hashlib.sha256(raw).hexdigest()))
        expect_verify_fail("verify-forged-boolean-receipt", "receipt schema/kind", boolean_receipt)
        def stale_receipt(d: Path) -> None:
            p = d / "stable-signing-receipt.json"
            r = json.loads(p.read_text(encoding="utf-8"))
            r["tag"] = "desktop-v9.9.9"
            raw = (json.dumps(r, indent=2, sort_keys=True) + "\n").encode()
            p.write_bytes(raw)
            mutate_manifest(d, lambda m: m["signing"].__setitem__("receiptSha256", hashlib.sha256(raw).hexdigest()))
        expect_verify_fail("verify-stale-receipt", "receipt tag/version/commit", stale_receipt)
        def forged_raw_notary(d: Path) -> None:
            p = d / "stable-signing-receipt.json"
            r = json.loads(p.read_text(encoding="utf-8"))
            r["tools"]["notarytool"]["parsed"]["status"] = "Accepted"
            r["tools"]["notarytool"]["rawOutput"] = '{"id":"forged","status":"Rejected","message":"no"}'
            r["tools"]["notarytool"]["rawOutputSha256"] = hashlib.sha256(r["tools"]["notarytool"]["rawOutput"].encode()).hexdigest()
            raw = (json.dumps(r, indent=2, sort_keys=True) + "\n").encode()
            p.write_bytes(raw)
            mutate_manifest(d, lambda m: m["signing"].__setitem__("receiptSha256", hashlib.sha256(raw).hexdigest()))
        expect_verify_fail("verify-forged-notary-receipt", "not Accepted", forged_raw_notary)
        def forge_authority(d: Path) -> None:
            p = d / "stable-signing-receipt.json"
            r = json.loads(p.read_text(encoding="utf-8"))
            r["tools"]["codesign"]["rawInspectOutput"] = r["tools"]["codesign"]["rawInspectOutput"].replace(
                "Developer ID Application:", "Apple Development:")
            r["tools"]["codesign"]["rawInspectOutputSha256"] = hashlib.sha256(
                r["tools"]["codesign"]["rawInspectOutput"].encode()).hexdigest()
            raw = (json.dumps(r, indent=2, sort_keys=True) + "\n").encode()
            p.write_bytes(raw)
            mutate_manifest(d, lambda m: m["signing"].__setitem__("receiptSha256", hashlib.sha256(raw).hexdigest()))
        expect_verify_fail("verify-forged-codesign-receipt", "Developer ID Application", forge_authority)
        def unsigned_as_stable(d: Path) -> None:
            mutate_manifest(d, lambda m: (
                m["release"].__setitem__("channel", "preview"),
                m["release"].__setitem__("preview", True),
            ))
        expect_verify_fail("verify-unsigned-preview-as-stable", "channel is not stable", unsigned_as_stable)
        # Real unsigned Preview artifact produced by existing packager must also fail stable verify.
        prev_out = tmp / "preview-artifact"
        prev_env = make_env(fakebin, tmp / "scratch-preview", creds=False)
        (tmp / "scratch-preview").mkdir(parents=True, exist_ok=True)
        prev_proc = run([sys.executable, str(PACKAGE), "package",
                         "--binary", str(binary), "--tag", "desktop-v0.0.1-preview.1",
                         "--version", version, "--commit", commit, "--channel", "preview",
                         "--output-dir", str(prev_out), "--inventory-dir", str(inv_dir)], prev_env)
        require(prev_proc.returncode == 0, f"preview fixture package failed: {prev_proc.stderr[-300:]}")
        vp = run([sys.executable, str(SIGN_SCRIPT), "verify", "--artifact-dir", str(prev_out),
                  "--tag", tag, "--version", version, "--commit", commit], make_env(fakebin, tmp / "scratch-preview", creds=False))
        require(vp.returncode != 0 and "channel is not stable" in vp.stderr,
                f"unsigned preview artifact accepted as stable: {vp.stderr}")
        record("verify-unsigned-preview-artifact-rejected", True, vp.stderr.strip())

        # 10. Ensure no secrets in any generated test artifact/logs; temp cleanup.
        for p in tmp.rglob("*"):
            if p.is_file() and p.name not in {"inventory"} and not p.is_symlink():
                try:
                    text = p.read_text(encoding="utf-8")
                except (UnicodeDecodeError, OSError):
                    continue
                if "FAKE_SECRET" not in p.name and p.suffix in {".json", ".log", ".txt", ".out"}:
                    # Fake keychain/expected scratch files may be binary; skip fake fixture scripts.
                    if "fakebin" in p.parts or p.name.startswith("fake-"):
                        continue
                    assert_no_secrets(text, str(p.relative_to(tmp)))
        write = {
            "status": "D6K_STABLE_SIGN_FAKE_TOOLS_OK",
            "fakeToolsOnly": True,
            "realAppleCredentialsUsed": False,
            "realSigningNotarizationPerformed": False,
            "published": False,
            "cases": len(results),
            "allPassed": all(r["passed"] for r in results),
            "elapsedSeconds": round(time.time() - started, 2),
            "results": results,
        }
        if args.json_out:
            args.json_out.parent.mkdir(parents=True, exist_ok=True)
            args.json_out.write_text(json.dumps(write, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        print(f"D6K_STABLE_SIGN_FAKE_TOOLS_OK cases={len(results)} fake_tools_only=true real_signing=false")
        for result in results:
            print(f"PASS: {result['name']}")
        return 0
    except TestFailure as error:
        print(f"D6K_TEST_FAILED: {error}", file=sys.stderr)
        return 1
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
