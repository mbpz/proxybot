#!/usr/bin/env python3
"""Regression tests for community Preview release metadata verification.

Pure unit cases exercise the trust binding between the manifest release
identity and the archive's bundle Info.plist / RELEASE-STATUS.txt without any
real binary or artifact. With --artifact-dir they also run verify-artifact
against a read-only Preview artifact copy and a few tampered manifest copies.

No network, real signing, real secrets or local release packaging.
"""
from __future__ import annotations

import argparse
import contextlib
import importlib.util
import io
import json
import os
import pathlib
import plistlib
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / ".github/scripts"
COMMUNITY_SCRIPT = SCRIPTS / "desktop_community_release_policy.py"
PACKAGE_SCRIPT = SCRIPTS / "desktop_release_package.py"
POLICY = SCRIPTS / "desktop_community_release_policy.json"
VERSION = "0.0.1"
PREVIEW = "5"
TAG = f"desktop-v{VERSION}-preview.{PREVIEW}"
COMMIT = "0123456789abcdef0123456789abcdef01234567"


def load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def base_inputs(community):
    version = VERSION
    preview = PREVIEW
    tag = TAG
    commit = COMMIT
    status_text = (
        "ProxyBot Desktop Preview — UNSIGNED PREVIEW (AD-HOC BUNDLE SIGNED FOR INTEGRITY ONLY), "
        "NOT DEVELOPER ID SIGNED, NOT NOTARIZED, NOT STAPLED, NOT GATEKEEPER-VERIFIED\n"
        f"tag={tag} version={version} commit={commit} channel=preview preview={preview}\n"
        "This is not a stable/GA release. Apple signing/notarization/Gatekeeper gates are BLOCKED/not claimed.\n"
    )
    status = status_text.encode("utf-8")
    manifest = {
        "release": {
            "channel": "preview",
            "preview": True,
            "tag": tag,
            "version": version,
            "previewNumber": preview,
            "commit": commit,
        },
        "source": {"tag": tag, "version": version, "commit": commit},
        "bundle": {"version": version},
        "archive": {"name": f"proxybot-desktop-{version}-preview-macos-arm64.tar.gz"},
    }
    top = {"RELEASE-STATUS.txt": status}
    app = {"RELEASE-STATUS.txt": status}
    app_contents = {
        community.APP_INFO_PLIST: plistlib.dumps(
            {"CFBundleShortVersionString": version, "CFBundleVersion": version}
        )
    }
    return manifest, top, app, app_contents


def run_unit_cases(community, package_module) -> int:
    manifest, top, app, app_contents = base_inputs(community)
    identity = community.validate_release_metadata(manifest, top, app, app_contents, package_module)
    assert identity == {
        "tag": TAG,
        "version": VERSION,
        "channel": "preview",
        "previewNumber": PREVIEW,
        "commit": COMMIT,
    }, identity
    print("PASS: valid Preview metadata identity accepted")
    count = 1

    cases: list[tuple[str, object, str]] = []

    def add(label, mutate, needle):
        cases.append((label, mutate, needle))

    add("version tamper", lambda m, t, a, c: m["release"].__setitem__("version", "9.9.9"),
        "release.version differs from release.tag version")
    add("tag tamper", lambda m, t, a, c: m["release"].__setitem__("tag", "desktop-v0.0.1-preview.9"),
        "differs from release.tag")
    add("previewNumber tamper", lambda m, t, a, c: m["release"].__setitem__("previewNumber", "9"),
        "release.previewNumber differs from release.tag preview number")
    add("stable tag rejected", lambda m, t, a, c: m["release"].__setitem__("tag", "desktop-v0.0.1"),
        "not a desktop preview tag")
    for field in ("tag", "version", "previewNumber", "channel", "commit"):
        add(f"missing release.{field}", lambda m, t, a, c, f=field: m["release"].pop(f),
            f"release.{field} is missing or not a string")
    add("release missing", lambda m, t, a, c: m.pop("release"),
        "release metadata is missing or invalid")
    for field, value in (("version", 99), ("version", True), ("tag", []),
                         ("previewNumber", 5), ("previewNumber", None)):
        add(f"wrong type release.{field}={value!r}",
            lambda m, t, a, c, f=field, v=value: m["release"].__setitem__(f, v),
            f"release.{field} is missing or not a string")
    add("source version differs", lambda m, t, a, c: m["source"].__setitem__("version", "9.9.9"),
        "source mapping differs from release tag/version/commit")
    add("source tag differs", lambda m, t, a, c: m["source"].__setitem__("tag", "desktop-v0.0.1-preview.1"),
        "source mapping differs from release tag/version/commit")
    add("bundle version differs", lambda m, t, a, c: m["bundle"].__setitem__("version", "9.9.9"),
        "bundle.version differs from release version")
    add("archive name differs", lambda m, t, a, c: m["archive"].__setitem__(
        "name", "proxybot-desktop-9.9.9-preview-macos-arm64.tar.gz"), "archive name differs")
    add("Info.plist missing", lambda m, t, a, c: c.clear(),
        "Preview app bundle Info.plist is missing")
    add("Info.plist version differs",
        lambda m, t, a, c: c.__setitem__(community.APP_INFO_PLIST, plistlib.dumps(
            {"CFBundleShortVersionString": "9.9.9", "CFBundleVersion": "9.9.9"})),
        "Info.plist version differs from release version")
    add("RELEASE-STATUS missing", lambda m, t, a, c: t.pop("RELEASE-STATUS.txt"),
        "missing RELEASE-STATUS.txt")
    add("RELEASE-STATUS version differs",
        lambda m, t, a, c: t.__setitem__("RELEASE-STATUS.txt",
            t["RELEASE-STATUS.txt"].replace(b"version=0.0.1", b"version=9.9.9")),
        "RELEASE-STATUS.txt metadata differs")
    add("RELEASE-STATUS commit differs",
        lambda m, t, a, c: t.__setitem__("RELEASE-STATUS.txt",
            t["RELEASE-STATUS.txt"].replace(COMMIT.encode(), b"f" * 40)),
        "RELEASE-STATUS.txt metadata differs")
    add("RELEASE-STATUS preview differs",
        lambda m, t, a, c: t.__setitem__("RELEASE-STATUS.txt",
            t["RELEASE-STATUS.txt"].replace(b"preview=5", b"preview=9")),
        "RELEASE-STATUS.txt metadata differs")
    add("RELEASE-STATUS malformed token",
        lambda m, t, a, c: t.__setitem__("RELEASE-STATUS.txt",
            t["RELEASE-STATUS.txt"].replace(b"channel=preview", b"channel")),
        "metadata token is malformed")
    add("app RELEASE-STATUS differs",
        lambda m, t, a, c: a.__setitem__("RELEASE-STATUS.txt", b"different\n"),
        "app bundle RELEASE-STATUS.txt differs")

    for label, mutate, needle in cases:
        manifest, top, app, app_contents = base_inputs(community)
        mutate(manifest, top, app, app_contents)
        stderr = io.StringIO()
        try:
            with contextlib.redirect_stderr(stderr):
                community.validate_release_metadata(manifest, top, app, app_contents, package_module)
        except SystemExit as exc:
            assert exc.code == 1, f"{label}: exit code {exc.code}"
        else:
            raise AssertionError(f"{label}: accepted invalid release metadata")
        output = stderr.getvalue()
        assert "DESKTOP_COMMUNITY_POLICY_BLOCKED:" in output, (label, output)
        assert needle in output, f"{label}: missing {needle!r} in {output!r}"
        print(f"PASS: rejected {label}")
        count += 1
    return count


def run_script(script: Path, artifact_dir: Path, policy: Path) -> subprocess.CompletedProcess:
    env = dict(os.environ)
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    return subprocess.run(
        [sys.executable, str(script), "verify-artifact",
         "--artifact-dir", str(artifact_dir), "--policy", str(policy)],
        capture_output=True, text=True, encoding="utf-8", errors="replace", env=env,
    )


def prepare_manifest_case(work: pathlib.Path, source: Path, label: str, mutate) -> Path:
    dest = work / label
    dest.mkdir(parents=True)
    manifest = json.loads((source / "release-manifest.json").read_text(encoding="utf-8"))
    archive = manifest["archive"]["name"]
    for name in (archive, archive + ".sha256"):
        (dest / name).symlink_to(source / name)
    mutate(manifest)
    (dest / "release-manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return dest


def run_artifact_cases(artifact_dir: Path) -> int:
    source = artifact_dir.resolve()
    assert (source / "release-manifest.json").is_file(), f"missing manifest under {source}"
    count = 0
    legal = run_script(COMMUNITY_SCRIPT, source, POLICY)
    assert legal.returncode == 0, f"legal artifact rejected: {legal.stdout}{legal.stderr}"
    for needle in ("COMMUNITY_ARTIFACT_VERIFY: PASS", "notice_preserved=true",
                   "rune_a11y=UNKNOWN", "required_texts=5"):
        assert needle in legal.stdout, (needle, legal.stdout)
    print("PASS: legal unsigned Preview artifact accepted (notice_preserved=true rune_a11y=UNKNOWN)")
    count += 1

    cases: list[tuple[str, object, str]] = [
        ("version tamper", lambda d: d["release"].__setitem__("version", "9.9.9"),
         "release.version differs from release.tag version"),
        ("tag tamper", lambda d: d["release"].__setitem__("tag", "desktop-v0.0.1-preview.9"),
         "differs from release.tag"),
        ("previewNumber tamper", lambda d: d["release"].__setitem__("previewNumber", "9"),
         "release.previewNumber differs from release.tag preview number"),
        ("missing version", lambda d: d["release"].pop("version"), "release.version is missing"),
        ("missing tag", lambda d: d["release"].pop("tag"), "release.tag is missing"),
        ("missing previewNumber", lambda d: d["release"].pop("previewNumber"),
         "release.previewNumber is missing"),
        ("wrong type version", lambda d: d["release"].__setitem__("version", 99),
         "release.version is missing or not a string"),
        ("wrong type tag", lambda d: d["release"].__setitem__("tag", []),
         "release.tag is missing or not a string"),
        ("wrong type previewNumber", lambda d: d["release"].__setitem__("previewNumber", 5),
         "release.previewNumber is missing or not a string"),
        ("source version tamper", lambda d: d["source"].__setitem__("version", "9.9.9"),
         "source mapping differs"),
        ("bundle version tamper", lambda d: d["bundle"].__setitem__("version", "9.9.9"),
         "bundle.version differs"),
    ]
    with tempfile.TemporaryDirectory(prefix="community-verifier-test-") as tmp:
        work = pathlib.Path(tmp)
        for label, mutate, needle in cases:
            case = prepare_manifest_case(work, source, label.replace(" ", "-"), mutate)
            result = run_script(COMMUNITY_SCRIPT, case, POLICY)
            assert result.returncode != 0, f"{label}: community verifier accepted tampered manifest"
            output = result.stdout + result.stderr
            assert "DESKTOP_COMMUNITY_POLICY_BLOCKED:" in output, (label, output)
            assert needle in output, f"{label}: missing {needle!r} in {output!r}"
            print(f"PASS: rejected manifest {label}")
            count += 1

        manifest = json.loads((source / "release-manifest.json").read_text(encoding="utf-8"))
        archive = manifest["archive"]["name"]
        version_case = work / "version-tamper"
        package = subprocess.run(
            [sys.executable, str(PACKAGE_SCRIPT), "verify", "--artifact-dir", str(version_case),
             "--channel", "preview"],
            capture_output=True, text=True, encoding="utf-8", errors="replace",
        )
        assert package.returncode != 0 and "DESKTOP_RELEASE_BLOCKED:" in package.stderr, (
            package.returncode, package.stdout, package.stderr,
        )
        print("PASS: combined package verify still rejects manifest version tamper")
        count += 1

        bad_policy = work / "policy-version-tampered.json"
        policy = json.loads(POLICY.read_text(encoding="utf-8"))
        policy["policyVersion"] = "9"
        bad_policy.write_text(json.dumps(policy, indent=2) + "\n", encoding="utf-8")
        result = run_script(COMMUNITY_SCRIPT, source, bad_policy)
        assert result.returncode != 0, "community verifier accepted tampered policy version"
        output = result.stdout + result.stderr
        assert "owner-approved value" in output or "SHA-256 mismatch" in output, output
        print("PASS: tampered owner policy still rejected")
        count += 1

        asset_dir = work / "asset-tampered"
        asset_dir.mkdir()
        shutil.copyfile(source / archive, asset_dir / archive)
        with (asset_dir / archive).open("ab") as handle:
            handle.write(b"x")
        (asset_dir / f"{archive}.sha256").symlink_to(source / f"{archive}.sha256")
        (asset_dir / "release-manifest.json").write_text(
            json.dumps(manifest, indent=2) + "\n", encoding="utf-8"
        )
        result = run_script(COMMUNITY_SCRIPT, asset_dir, POLICY)
        assert result.returncode != 0, "community verifier accepted tampered archive asset"
        output = result.stdout + result.stderr
        assert "Preview archive checksum differs" in output, output
        print("PASS: tampered archive asset still rejected")
        count += 1
    return count


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--artifact-dir", type=Path,
                        help="read-only Preview artifact directory to exercise end-to-end")
    args = parser.parse_args()
    sys.path.insert(0, str(SCRIPTS))
    community = load_module("desktop_community_release_policy", COMMUNITY_SCRIPT)
    package_module = community.load_package_module()
    cases = run_unit_cases(community, package_module)
    if args.artifact_dir:
        cases += run_artifact_cases(args.artifact_dir)
    print(f"COMMUNITY_POLICY_VERIFIER_TEST_OK cases={cases} artifact_e2e={bool(args.artifact_dir)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
