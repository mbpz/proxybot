#!/usr/bin/env python3
"""CI-only functional regression for the Desktop stable sign/download/verify chain.

Two phases are meant to run in separate GitHub Actions jobs:

  sign             build synthetic fixtures, run `desktop_stable_sign.py sign`
                   with TEST-ONLY fake Apple tools, assert nested binary signing
                   order/runtime/GPL/receipt/manifest/archive bindings and leave
                   the artifact directory for upload.
  verify-downloaded
                   build a fresh fake-tool directory, run `desktop_stable_sign.py
                   verify` against the downloaded artifact, then exercise
                   tamper/missing-material fail-closed cases.

No real Apple credentials are read, no real signing/notarization occurs and no
release is published.  The cleared license inventory is an explicitly marked
test-only fixture and is never license evidence or release approval.
"""
from __future__ import annotations

import argparse
import base64
import gzip
import hashlib
import io
import json
import os
import pathlib
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SIGN_SCRIPT = ROOT / ".github/scripts/desktop_stable_sign.py"
INVENTORY_SCRIPT = ROOT / ".github/scripts/desktop_release_inventory.py"
RUNTIME_CHECKER = ROOT / "desktop/scripts/check_bundled_runtime.py"
BUNDLE_NAME = "ProxyBot.app"
BUNDLE_ID = "com.proxybot.desktop"
IDENTITY = "Developer ID Application: ProxyBot Fake (FAKE123456)"
TAG = "desktop-v0.0.3"
VERSION = "0.0.3"
COMMIT = "0123456789abcdef0123456789abcdef01234567"
NESTED_NAMES = ("proxybot", "sing-box", "ProxyBotHelper")

FAKE_TOOLS = {
    "security": r'''#!/usr/bin/env python3
import pathlib, sys
args = sys.argv[1:]
op = args[0] if args else ""
if op == "create-keychain":
    path = pathlib.Path(args[-1]); path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("fake-keychain\n")
elif op == "delete-keychain":
    try: pathlib.Path(args[-1]).unlink()
    except OSError: pass
elif op == "find-identity":
    print('  1) 0123456789ABCDEF "Developer ID Application: ProxyBot Fake (FAKE123456)"')
    print("     1 valid identities found")
sys.exit(0)
''',
    "codesign": r'''#!/usr/bin/env python3
import json, os, pathlib, sys
args = sys.argv[1:]
log = os.environ.get("FAKE_CODESIGN_LOG")
path = pathlib.Path(args[-1]) if args else pathlib.Path("")
op = "sign" if "--sign" in args else "verify" if "--verify" in args else "inspect" if "-d" in args else "other"
if log:
    with open(log, "a", encoding="utf-8") as f:
        f.write(json.dumps({"op": op, "path": str(path)}, sort_keys=True) + "\n")
identity = ""
if "--sign" in args:
    idx = args.index("--sign")
    identity = args[idx + 1] if idx + 1 < len(args) else ""
if "--sign" in args:
    if path.is_dir():
        sig = path / "Contents/_CodeSignature"
        sig.mkdir(parents=True, exist_ok=True)
        text = "fake CodeResources identity=" + identity + " target=" + str(path) + "\n"
        (sig / "CodeResources").write_text(text, encoding="utf-8")
    else:
        with open(path, "ab") as f:
            f.write(("\nFAKE_CODESIGN_SIGNATURE identity=" + identity + "\n").encode())
    print("signed " + str(path))
    sys.exit(0)
if "--verify" in args:
    if path.is_dir():
        sig = path / "Contents/_CodeSignature/CodeResources"
        if not sig.is_file():
            print("missing CodeResources", file=sys.stderr)
            sys.exit(1)
    print(str(path) + ": valid on disk", file=sys.stderr)
    print(str(path) + ": satisfies its Designated Requirement", file=sys.stderr)
    sys.exit(0)
if "-d" in args:
    lines = [
        "Executable=" + str(path) + "/Contents/MacOS/ProxyBot",
        "Identifier=com.proxybot.desktop",
        "Format=app bundle with Mach-O thin (arm64)",
        "CodeDirectory v=20500 size=100 flags=0x10000 hashes=1 location=embedded",
        "Authority=" + os.environ.get("FAKE_CODESIGN_AUTHORITY", "Developer ID Application: ProxyBot Fake (FAKE123456)"),
        "Authority=Developer ID Certification Authority",
        "Authority=Apple Root CA",
        "Timestamp=Dec 27, 2026 at 12:00:00",
        "TeamIdentifier=FAKE123456",
        "Sealed Resources version=2 rules=13 files=1",
        "Internal requirements count=1 size=10",
        "flags=0x10000(runtime)",
    ]
    print("\n".join(lines), file=sys.stderr)
    sys.exit(0)
sys.exit(0)
''',
    "xcrun": r'''#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
if args and args[0] == "notarytool":
    print(json.dumps({"id": "fake-notary-submission-0001", "status": "Accepted", "message": "Processing complete"}))
    sys.exit(0)
if len(args) >= 2 and args[0] == "stapler":
    print("The staple and validate action worked!" if args[1] == "staple" else "The validate action worked!")
    sys.exit(0)
sys.exit(0)
''',
    "spctl": r'''#!/usr/bin/env python3
import sys
if "--assess" not in sys.argv or "--type" not in sys.argv:
    sys.exit(2)
print("ProxyBot.app: accepted", file=sys.stderr)
print("source=Notarized Developer ID", file=sys.stderr)
sys.exit(0)
''',
    "ditto": r'''#!/usr/bin/env python3
import pathlib, sys
args = sys.argv[1:]
if not args:
    sys.exit(1)
pathlib.Path(args[-1]).write_bytes(b"fake-notarization-zip")
sys.exit(0)
''',
}


class FunctionalFailure(Exception):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise FunctionalFailure(message)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    return sha256_bytes(path.read_bytes())


def run(cmd: list[str], env: dict[str, str], timeout: int = 300) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, capture_output=True, text=True, env=env, timeout=timeout, check=False)


def clean_env(extra: dict[str, str]) -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if not k.startswith("DESKTOP_")}
    env.update({"PYTHONDONTWRITEBYTECODE": "1"})
    env.update(extra)
    return env


def write_fake_tools(directory: Path) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    for name, text in FAKE_TOOLS.items():
        path = directory / name
        path.write_text(text, encoding="utf-8")
        path.chmod(0o755)
    os.symlink(sys.executable, directory / "python3")
    (directory / "TEST_ONLY_FAKE_TOOLS").write_text(
        "explicit test-only fake tool marker\n", encoding="utf-8")


def fake_env(tools: Path, scratch: Path, *, creds: bool, extra: dict[str, str] | None = None) -> dict[str, str]:
    env = clean_env({
        "PATH": f"{tools}:{os.environ.get('PATH', '')}",
        "FAKE_CODESIGN_LOG": str(scratch / "codesign.log"),
        "FAKE_SECURITY_LOG": str(scratch / "security.log"),
        **({"DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64": base64.b64encode(b"FAKE_SECRET_P12_BYTES").decode(),
            "DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD": "FAKE_SECRET_P12_PASSWORD_VALUE",
            "DESKTOP_MACOS_KEYCHAIN_PASSWORD": "FAKE_SECRET_KEYCHAIN_PASSWORD_VALUE",
            "DESKTOP_APPLE_NOTARY_KEY_ID": "FAKE_KEY_ID_VALUE",
            "DESKTOP_APPLE_NOTARY_ISSUER_ID": "FAKE_ISSUER_ID_VALUE",
            "DESKTOP_APPLE_NOTARY_KEY_P8_BASE64": base64.b64encode(b"FAKE_SECRET_P8_BYTES").decode()}
           if creds else {}),
        **(extra or {}),
    })
    return env


def synthetic_arm64_executable(path: Path, payload: bytes) -> None:
    # Thin 64-bit little-endian arm64 MH_EXECUTE header; fake-tools tests skip
    # real probes, and signing alters these bytes just like codesign does.
    path.write_bytes(struct.pack("<IiiIIIII", 0xFEEDFACF, 0x0100000C, 0, 2, 0, 0, 0, 0) + payload)
    path.chmod(0o755)


def build_fixtures(work: Path) -> dict[str, Path]:
    inv_dir = work / "inventory"
    scratch = work / "scratch-inventory"
    scratch.mkdir(parents=True, exist_ok=True)
    tools = work / "fakebin-inventory"
    write_fake_tools(tools)
    proc = run([sys.executable, str(INVENTORY_SCRIPT), "--output-dir", str(inv_dir)],
               fake_env(tools, scratch, creds=False), timeout=600)
    require(proc.returncode == 0, f"inventory generation failed: {proc.stderr[-800:]}")
    # TEST-ONLY cleared fixture; same construction as the existing signing test.
    doc = json.loads((inv_dir / "THIRD_PARTY_INVENTORY.json").read_text(encoding="utf-8"))
    doc["testOnlyClearedFixture"] = {
        "purpose": "CI fake-tools functional regression only; NOT license evidence or release approval",
        "clearFieldsEditedInTempCopy": True,
    }
    summary = doc["summary"]
    summary.update({
        "clear_for_release": True, "unknown_license_packages": 0,
        "unknown_registry_packages": 0, "unknown_rune_packages": 0,
        "unknown_workspace_packages": 0, "unknown_packages": [],
        "traceable_packages": summary["lock_packages"], "provenance_manifest_errors": 0,
        "stale_provenance_entries": 0,
    })
    doc["unknowns"] = []
    for entry in doc.get("packages") or []:
        if entry.get("licenseStatus") != "traceable":
            entry["license"] = "MIT"
            entry["licenseStatus"] = "traceable"
            entry["licenseSource"] = "TEST-ONLY cleared fixture; not license evidence or release approval"
        if entry.get("noticeRequired") and not entry.get("noticeFiles"):
            entry["noticeFiles"] = ["licenses/texts/test-only-placeholder"]
        if entry.get("licenseStatus") == "traceable" and not entry.get("licenseFiles"):
            entry["licenseFiles"] = [{"sha256": "0" * 64,
                                      "bundlePath": "licenses/texts/test-only-placeholder"}]
    provenance = doc.get("licenseProvenance")
    if isinstance(provenance, dict):
        provenance["issues"] = []
        provenance["staleEntries"] = []
    (inv_dir / "THIRD_PARTY_INVENTORY.json").write_text(
        json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    binary = work / "fake-arm64-binary"
    synthetic_arm64_executable(binary, b"desktop-fixture\n")
    host_program = work / "bin/proxybot"
    singbox_program = work / "bin/sing-box"
    helper_program = work / "bin/ProxyBotHelper"
    host_program.parent.mkdir(parents=True, exist_ok=True)
    synthetic_arm64_executable(host_program, b"gateway-host-fixture\n")
    synthetic_arm64_executable(singbox_program, b"singbox-fixture\n")
    synthetic_arm64_executable(helper_program, b"privileged-helper-fixture\n")
    runtime_manifest = work / "bundled-runtime.manifest.json"
    gen = run([sys.executable, str(RUNTIME_CHECKER), "generate",
               "--gateway-host-program", str(host_program),
               "--singbox-program", str(singbox_program),
               "--output", str(runtime_manifest),
               "--desktop-version", VERSION, "--fake"], clean_env({}))
    require(gen.returncode == 0 and "BUNDLED_RUNTIME_MANIFEST_OK" in gen.stdout,
            f"runtime manifest generation failed: {gen.stderr[-600:]}")
    source_archive = work / "sing-box-1.14.4-source.tar.gz"
    source_archive.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(source_archive, "w:gz") as archive:
        info = tarfile.TarInfo("sing-box-1.14.4/README.md")
        data = b"corresponding source fixture\n"
        info.size = len(data)
        archive.addfile(info, io.BytesIO(data))
    return {"inventory": inv_dir, "binary": binary, "host": host_program,
            "singbox": singbox_program, "helper": helper_program,
            "manifest": runtime_manifest,
            "source_archive": source_archive}


def sign_phase(args: argparse.Namespace) -> int:
    out_dir = args.artifact_dir.resolve()
    require(not out_dir.exists(), f"artifact dir must not exist yet: {out_dir}")
    work = Path(tempfile.mkdtemp(prefix="d6k-functional-sign-"))
    try:
        fixtures = build_fixtures(work)
        tools = work / "fakebin"
        write_fake_tools(tools)
        scratch = work / "scratch-sign"
        scratch.mkdir(parents=True, exist_ok=True)
        env = fake_env(tools, scratch, creds=True)
        log = scratch / "codesign.log"
        proc = run([sys.executable, str(SIGN_SCRIPT), "sign",
                    "--binary", str(fixtures["binary"]),
                    "--gateway-host-program", str(fixtures["host"]),
                    "--singbox-program", str(fixtures["singbox"]),
                    "--helper-program", str(fixtures["helper"]),
                    "--runtime-manifest", str(fixtures["manifest"]),
                    "--singbox-source-archive", str(fixtures["source_archive"]),
                    "--inventory-dir", str(fixtures["inventory"]),
                    "--tag", TAG, "--version", VERSION, "--commit", COMMIT,
                    "--output-dir", str(out_dir), "--notary-timeout-seconds", "30",
                    "--test-only-fake-tool-dir", str(tools)], env)
        require(proc.returncode == 0, f"sign failed: {proc.stderr[-1200:]}")
        require("DESKTOP_STABLE_SIGNING: PASS" in proc.stdout, "sign PASS marker missing")
        require(not scratch.joinpath("codesign.log").exists() or log.exists(), "codesign log missing")
        events = [json.loads(line) for line in log.read_text(encoding="utf-8").splitlines() if line]
        signs = [Path(e["path"]).name if not Path(e["path"]).name.endswith(".app") else BUNDLE_NAME
                 for e in events if e["op"] == "sign"]
        expected_order = ["proxybot", "sing-box", "ProxyBotHelper", BUNDLE_NAME]
        require(signs == expected_order, f"codesign sign order {signs} != {expected_order}")

        manifest = json.loads((out_dir / "release-manifest.json").read_text(encoding="utf-8"))
        receipt = json.loads((out_dir / "stable-signing-receipt.json").read_text(encoding="utf-8"))
        archive_name = manifest["archive"]["name"]
        archive = out_dir / archive_name
        archive_sha = sha256_file(archive)
        require(receipt["artifact"]["sha256"] == archive_sha
                and receipt["artifact"]["bytes"] == archive.stat().st_size,
                "receipt does not bind final archive bytes")
        require(manifest["signing"]["receiptSha256"] == sha256_file(out_dir / "stable-signing-receipt.json"),
                "manifest does not bind final receipt bytes")
        nested = receipt["tools"]["codesign"].get("nestedSignatures")
        require(isinstance(nested, list) and [item.get("name") for item in nested] == list(NESTED_NAMES),
                f"receipt nested signatures missing: {nested!r}")
        require(all(item.get("signExitCode") == 0 and len(item.get("rawOutputSha256", "")) == 64 for item in nested),
                "receipt nested signature exit codes/hashes invalid")

        extract = work / "extract"
        extract.mkdir()
        with tarfile.open(archive, "r:gz") as tar:
            members = tar.getmembers()
            require(all(m.isreg() for m in members), "archive contains non-regular entry")
            tar.extractall(extract, filter="data")
        archive_modes = {m.name: m.mode for m in members}
        for executable_rel in (
            f"{BUNDLE_NAME}/Contents/MacOS/ProxyBot",
            f"{BUNDLE_NAME}/Contents/Resources/bin/proxybot",
            f"{BUNDLE_NAME}/Contents/Resources/bin/sing-box",
            f"{BUNDLE_NAME}/Contents/Library/HelperTools/ProxyBotHelper",
        ):
            require(bool(archive_modes.get(executable_rel, 0) & 0o111),
                    f"archive lost executable mode: {executable_rel}")
        resources = extract / BUNDLE_NAME / "Contents/Resources"
        signed_host = (resources / "bin/proxybot").read_bytes()
        signed_singbox = (resources / "bin/sing-box").read_bytes()
        signed_helper = (
            extract / BUNDLE_NAME / "Contents/Library/HelperTools/ProxyBotHelper"
        ).read_bytes()
        require(b"FAKE_CODESIGN_SIGNATURE" in signed_host and b"FAKE_CODESIGN_SIGNATURE" in signed_singbox,
                "nested binaries were not signed before archiving")
        require(b"FAKE_CODESIGN_SIGNATURE" in signed_helper,
                "privileged helper was not signed before archiving")
        helper_plist_path = (
            extract
            / BUNDLE_NAME
            / "Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist"
        )
        require(helper_plist_path.is_file(), "helper LaunchDaemon plist missing from signed bundle")
        helper_plist_text = helper_plist_path.read_text(encoding="utf-8")
        require(
            "com.proxybot.desktop.helper" in helper_plist_text
            and "Contents/Library/HelperTools/ProxyBotHelper" in helper_plist_text
            and "<key>RunAtLoad</key>" in helper_plist_text
            and "<key>KeepAlive</key>" in helper_plist_text,
            "helper LaunchDaemon plist content differs from the fixed contract",
        )
        helper_meta = manifest["bundle"].get("helperProgram") or {}
        require(
            helper_meta.get("path")
            == f"{BUNDLE_NAME}/Contents/Library/HelperTools/ProxyBotHelper"
            and helper_meta.get("plistPath")
            == f"{BUNDLE_NAME}/Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist"
            and helper_meta.get("kind") == "bundled-privileged-helper"
            and helper_meta.get("sha256") == sha256_bytes(signed_helper)
            and helper_meta.get("bytes") == len(signed_helper)
            and helper_meta.get("executable") is True
            and helper_meta.get("plistSha256") == sha256_file(helper_plist_path)
            and helper_meta.get("plistBytes") == helper_plist_path.stat().st_size,
            f"release manifest helper metadata binding invalid: {helper_meta!r}",
        )
        runtime_manifest_path = resources / "runtime/bundled-runtime.manifest.json"
        runtime_manifest = json.loads(runtime_manifest_path.read_text(encoding="utf-8"))
        by_name = {item["name"]: item for item in runtime_manifest["components"]}
        require(by_name["proxybot-gateway-host"]["sha256"] == sha256_bytes(signed_host)
                and by_name["sing-box"]["sha256"] == sha256_bytes(signed_singbox),
                "runtime manifest was not regenerated from signed nested binaries")
        require(manifest["bundle"]["bundledRuntime"]["manifestSha256"]
                == sha256_file(runtime_manifest_path),
                "release manifest does not bind regenerated runtime manifest")
        source_path = extract / "sing-box-1.14.4-source.tar.gz"
        require(manifest["bundle"]["bundledRuntime"]["sourceArchive"]["sha256"] == sha256_file(source_path),
                "release manifest does not bind corresponding source archive")
        gpl_text = (resources / "licenses/SING-BOX-GPL-3.0.txt").read_text(encoding="utf-8", errors="replace")
        require("GNU GENERAL PUBLIC LICENSE" in gpl_text and "Version 3" in gpl_text,
                "GPL-3.0 text missing from signed bundle")
        for required in ("THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.md",
                         "THIRD_PARTY_INVENTORY.json", "THIRD_PARTY_SBOM.cdx.json",
                         "LICENSE", "licenses/SING-BOX-SOURCE-OFFER.md", "licenses/SING-BOX-NOTICES.md"):
            require((extract / required).is_file() and (resources / required).is_file(),
                    f"required license/runtime material missing: {required}")
        require(gpl_text == (extract / "licenses/SING-BOX-GPL-3.0.txt").read_text(encoding="utf-8", errors="replace"),
                "GPL text top-level/Resources copies differ")
        metadata = {"tag": TAG, "version": VERSION, "commit": COMMIT,
                    "archiveName": archive_name, "archiveSha256": archive_sha,
                    "fakeToolsOnly": True, "realSigningNotarizationPerformed": False}
        (out_dir / "ci-functional-fixture.json").write_text(
            json.dumps(metadata, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        if args.report:
            args.report.parent.mkdir(parents=True, exist_ok=True)
            args.report.write_text(json.dumps({"phase": "sign", "passed": True, **metadata},
                                              indent=2, sort_keys=True) + "\n", encoding="utf-8")
        print("DESKTOP_STABLE_FUNCTIONAL_SIGN_OK nested_order=proxybot,sing-box,ProxyBotHelper,app "
              "runtime_manifest_regenerated=true tamper_suite=phase2 fake_tools_only=true")
        return 0
    finally:
        shutil.rmtree(work, ignore_errors=True)
        # Never leave synthetic signing secrets or temp work behind.
        shutil.rmtree(out_dir.parent / ".desktop-stable-stage", ignore_errors=True)


def rewrite_archive_and_bindings(directory: Path, mutate) -> None:
    """Mutate extracted contents and rebuild all OUTER bindings.

    This keeps archive/manifest/receipt/sidecar self-consistent so that the
    verifier must catch the mutation at the inner runtime/license/signature
    layer rather than only via the outer archive checksum.
    """
    manifest_path = directory / "release-manifest.json"
    receipt_path = directory / "stable-signing-receipt.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    archive_name = manifest["archive"]["name"]
    archive_path = directory / archive_name
    root = Path(tempfile.mkdtemp(prefix="d6k-rebuild-"))
    try:
        with tarfile.open(archive_path, "r:gz") as tar:
            tar.extractall(root, filter="data")
        mutate(root)
        files = sorted(p for p in root.rglob("*") if p.is_file())
        require(all(not p.is_symlink() for p in files), "rebuilt archive contains symlink")
        with tarfile.open(archive_path, "w:gz") as tar:
            for path in files:
                rel = path.relative_to(root).as_posix()
                info = tarfile.TarInfo(rel)
                info.size = path.stat().st_size
                info.mode = path.stat().st_mode & 0o777
                tar.addfile(info, io.BytesIO(path.read_bytes()))
        archive_sha = sha256_file(archive_path)
        archive_bytes = archive_path.stat().st_size
        manifest["archive"]["sha256"] = archive_sha
        manifest["archive"]["bytes"] = archive_bytes
        manifest["files"] = [
            {"path": p.relative_to(root).as_posix(), "bytes": p.stat().st_size,
             "sha256": sha256_file(p)} for p in files
        ]
        receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
        receipt["artifact"]["sha256"] = archive_sha
        receipt["artifact"]["bytes"] = archive_bytes
        receipt_bytes = (json.dumps(receipt, indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode()
        receipt_path.write_bytes(receipt_bytes)
        manifest["signing"]["receiptSha256"] = sha256_bytes(receipt_bytes)
        (directory / f"{archive_name}.sha256").write_text(f"{archive_sha}  {archive_name}\n", encoding="utf-8")
        manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    finally:
        shutil.rmtree(root, ignore_errors=True)


def verify_downloaded_phase(args: argparse.Namespace) -> int:
    artifact_dir = args.artifact_dir.resolve()
    metadata = json.loads((artifact_dir / "ci-functional-fixture.json").read_text(encoding="utf-8"))
    work = Path(tempfile.mkdtemp(prefix="d6k-functional-verify-"))
    results: list[str] = []
    try:
        tools = work / "fakebin"
        write_fake_tools(tools)
        scratch = work / "scratch-verify"
        scratch.mkdir(parents=True, exist_ok=True)
        env = fake_env(tools, scratch, creds=False)

        def run_verify(directory: Path, label: str, timeout: int = 300) -> subprocess.CompletedProcess[str]:
            return run([sys.executable, str(SIGN_SCRIPT), "verify", "--artifact-dir", str(directory),
                        "--tag", metadata["tag"], "--version", metadata["version"],
                        "--commit", metadata["commit"], "--test-only-fake-tool-dir", str(tools)],
                       env, timeout=timeout)

        proc = run_verify(artifact_dir, "downloaded")
        require(proc.returncode == 0 and "DESKTOP_STABLE_VERIFY: PASS" in proc.stdout,
                f"downloaded artifact verify failed: {proc.stderr[-1200:]}")
        results.append("downloaded-artifact-verify-success")

        def expect_fail(label: str, needle: str, mutate) -> None:
            dst = work / f"tamper-{label}"
            shutil.copytree(artifact_dir, dst)
            mutate(dst)
            p = run_verify(dst, label)
            require(p.returncode != 0 and needle.lower() in p.stderr.lower(),
                    f"{label}: expected failure containing {needle!r}, got rc={p.returncode}: {p.stderr.strip()[:500]}")
            results.append(label)

        archive_name = metadata["archiveName"]

        def raw_archive_tamper(directory: Path) -> None:
            path = directory / archive_name
            path.write_bytes(path.read_bytes() + b"x")
        expect_fail("archive-bytes-tamper", "checksum mismatch", raw_archive_tamper)

        def receipt_tamper(directory: Path) -> None:
            p = directory / "stable-signing-receipt.json"
            r = json.loads(p.read_text(encoding="utf-8"))
            r["tools"]["notarytool"]["parsed"]["status"] = "Rejected"
            p.write_text(json.dumps(r, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        expect_fail("receipt-bytes-tamper", "receipt hash differs from manifest", receipt_tamper)

        def manifest_tamper(directory: Path) -> None:
            p = directory / "release-manifest.json"
            m = json.loads(p.read_text(encoding="utf-8"))
            m["bundle"]["bundleId"] = "com.example.wrong"
            p.write_text(json.dumps(m, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        expect_fail("manifest-bytes-tamper", "bundle identity", manifest_tamper)

        def nested_binary_tamper(root: Path) -> None:
            p = root / BUNDLE_NAME / "Contents/Resources/bin/sing-box"
            p.write_bytes(p.read_bytes() + b"tampered")
        expect_fail("nested-binary-inner-tamper", "bundled runtime", lambda d: rewrite_archive_and_bindings(d, nested_binary_tamper))

        def helper_binary_tamper(root: Path) -> None:
            p = root / BUNDLE_NAME / "Contents/Library/HelperTools/ProxyBotHelper"
            p.write_bytes(p.read_bytes() + b"tampered-helper")
        expect_fail("helper-binary-inner-tamper", "privileged helper", lambda d: rewrite_archive_and_bindings(d, helper_binary_tamper))

        def helper_plist_tamper(root: Path) -> None:
            p = root / BUNDLE_NAME / "Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist"
            p.write_text(p.read_text(encoding="utf-8").replace("<key>KeepAlive</key>", "<key>Disabled</key>"),
                         encoding="utf-8")
        expect_fail("helper-plist-inner-tamper", "helper plist", lambda d: rewrite_archive_and_bindings(d, helper_plist_tamper))

        def gpl_tamper(root: Path) -> None:
            for rel in ("licenses/SING-BOX-GPL-3.0.txt",
                        f"{BUNDLE_NAME}/Contents/Resources/licenses/SING-BOX-GPL-3.0.txt"):
                (root / rel).write_text("not a license\n", encoding="utf-8")
        expect_fail("gpl-material-inner-tamper", "GPL text", lambda d: rewrite_archive_and_bindings(d, gpl_tamper))

        def missing_source(root: Path) -> None:
            (root / "sing-box-1.14.4-source.tar.gz").unlink()
        expect_fail("missing-corresponding-source", "required", lambda d: rewrite_archive_and_bindings(d, missing_source))

        def nested_receipt_tamper(directory: Path) -> None:
            p = directory / "stable-signing-receipt.json"
            r = json.loads(p.read_text(encoding="utf-8"))
            r["tools"]["codesign"]["nestedSignatures"] = []
            raw = (json.dumps(r, indent=2, sort_keys=True) + "\n").encode()
            p.write_bytes(raw)
            mp = directory / "release-manifest.json"
            m = json.loads(mp.read_text(encoding="utf-8"))
            m["signing"]["receiptSha256"] = sha256_bytes(raw)
            mp.write_text(json.dumps(m, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        expect_fail("receipt-nested-signature-tamper", "nested", nested_receipt_tamper)

        report = {"phase": "verify-downloaded", "passed": True, "cases": len(results),
                  "results": results, "fakeToolsOnly": True,
                  "realSigningNotarizationPerformed": False}
        if args.report:
            args.report.parent.mkdir(parents=True, exist_ok=True)
            args.report.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        print(f"DESKTOP_STABLE_FUNCTIONAL_VERIFY_OK downloaded=true tamper_cases={len(results) - 1} "
              "inner_runtime_gpl_receipt_fail_closed=true fake_tools_only=true")
        return 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--phase", choices=["sign", "verify-downloaded"], required=True)
    parser.add_argument("--artifact-dir", type=Path, required=True)
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    try:
        if args.phase == "sign":
            return sign_phase(args)
        return verify_downloaded_phase(args)
    except (FunctionalFailure, OSError, subprocess.SubprocessError, json.JSONDecodeError) as error:
        print(f"DESKTOP_STABLE_FUNCTIONAL_FAILED: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
