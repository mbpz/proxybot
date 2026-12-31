#!/usr/bin/env python3
"""Regression tests for T02 gates' read-only published-artifact mode.

Uses synthetic fixtures and a subprocess spy only: never builds, packages,
launches an App, or touches user profiles/release artifacts.
"""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import io
import json
import os
import plistlib
import shutil
import struct
import sys
import tarfile
import tempfile
import unittest
from contextlib import redirect_stderr
from dataclasses import dataclass
from pathlib import Path
from types import SimpleNamespace

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))
import desktop_gate_artifact as artifact  # noqa: E402

GATE_FILES = (
    "min53-gateway-sidecar-gate.py",
    "min55-wg-profile-gate.py",
    "min65-ca-page-gate.py",
)


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _macho(cputype: int = 0x0100000C, tail: bytes = b"fixture") -> bytes:
    return struct.pack("<IIII", 0xFEEDFACF, cputype, 0, 2) + tail + b"\x00" * 48


@dataclass(frozen=True)
class Fixture:
    root: Path
    tag: str
    commit: str
    version: str
    archive: Path
    manifest: dict


def build_fixture(
    root: Path,
    *,
    version: str = "0.0.1",
    preview: str = "5",
    commit: str = "a" * 40,
    tag: str | None = None,
    gui_bytes: bytes | None = None,
    sidecar_bytes: bytes | None = None,
    sidecar_mode: int = 0o755,
    extra_members: dict[str, bytes] | None = None,
) -> Fixture:
    tag = tag or f"desktop-v{version}-preview.{preview}"
    archive_name = f"proxybot-desktop-{version}-preview-macos-arm64.tar.gz"
    gui = gui_bytes or _macho(tail=b"GUI")
    sidecar = sidecar_bytes or _macho(tail=b"SIDECAR")
    status_text = (
        "ProxyBot Desktop Preview — UNSIGNED PREVIEW (AD-HOC BUNDLE SIGNED FOR INTEGRITY ONLY), "
        "NOT DEVELOPER ID SIGNED, NOT NOTARIZED, NOT STAPLED, NOT GATEKEEPER-VERIFIED\n"
        f"tag={tag} version={version} commit={commit} channel=preview preview={preview}\n"
        "This is not a stable/GA release.\n"
    )
    info = plistlib.dumps(
        {
            "CFBundleIdentifier": "com.proxybot.desktop",
            "CFBundleShortVersionString": version,
            "CFBundleVersion": version,
            "CFBundleExecutable": "ProxyBot",
        }
    )
    files: dict[str, bytes] = {
        "LICENSE": b"MIT fixture\n",
        "RELEASE-STATUS.txt": status_text.encode(),
        "THIRD_PARTY_INVENTORY.json": b'{"summary":{}}\n',
        "THIRD_PARTY_LICENSES.md": b"licenses fixture\n",
        "THIRD_PARTY_NOTICES.md": b"notices fixture\n",
        "THIRD_PARTY_SBOM.cdx.json": b'{"bomFormat":"CycloneDX"}\n',
        "ProxyBot.app/Contents/Info.plist": info,
        "ProxyBot.app/Contents/MacOS/ProxyBot": gui,
        "ProxyBot.app/Contents/Resources/bin/proxybot": sidecar,
    }
    modes = {name: 0o644 for name in files}
    modes["ProxyBot.app/Contents/MacOS/ProxyBot"] = 0o755
    modes["ProxyBot.app/Contents/Resources/bin/proxybot"] = sidecar_mode
    members = dict(files)
    if extra_members:
        members.update(extra_members)
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as handle:
        for name, data in members.items():
            info_obj = tarfile.TarInfo(name)
            info_obj.size = len(data)
            info_obj.mode = modes.get(name, 0o644)
            info_obj.mtime = 0
            handle.addfile(info_obj, io.BytesIO(data))
    archive_bytes = buffer.getvalue()
    records = [
        {"path": name, "bytes": len(data), "sha256": _sha(data)}
        for name, data in sorted(files.items())
    ]
    manifest = {
        "schemaVersion": 1,
        "source": {
            "commit": commit,
            "desktopDirectory": "desktop",
            "repository": "mbpz/proxybot",
            "tag": tag,
            "version": version,
        },
        "release": {
            "channel": "preview",
            "commit": commit,
            "preview": True,
            "previewNumber": preview,
            "tag": tag,
            "version": version,
        },
        "platforms": {
            "macos": {
                "arch": "arm64",
                "artifact": archive_name,
                "preview": True,
                "signing": "unsigned-preview-not-notarized",
            }
        },
        "signing": {
            "adHocSignature": "adhoc-bundle-signed-not-developer-id-not-notarized",
            "adHocSigned": True,
            "developerIdSigned": False,
            "evidence": None,
            "gatekeeper": False,
            "notarized": False,
            "stapled": False,
            "status": "unsigned-preview-not-notarized",
            "unsigned": True,
        },
        "archive": {
            "bytes": len(archive_bytes),
            "name": archive_name,
            "sha256": _sha(archive_bytes),
        },
        "bundle": {
            "app": "ProxyBot.app",
            "bundleId": "com.proxybot.desktop",
            "displayName": "ProxyBot Preview",
            "executable": "ProxyBot",
            "gatewayHostProgram": {
                "bytes": len(sidecar),
                "executable": True,
                "kind": "bundled-lite-cli-sidecar",
                "path": "ProxyBot.app/Contents/Resources/bin/proxybot",
                "sha256": _sha(sidecar),
            },
            "version": version,
        },
        "files": records,
    }
    root.mkdir(parents=True, exist_ok=True)
    archive = root / archive_name
    archive.write_bytes(archive_bytes)
    (root / "release-manifest.json").write_text(json.dumps(manifest, indent=1), encoding="utf-8")
    (root / f"{archive_name}.sha256").write_text(
        f"{_sha(archive_bytes)}  {archive_name}\n", encoding="utf-8"
    )
    (root / "RELEASE-STATUS.txt").write_text(status_text, encoding="utf-8")
    return Fixture(root=root, tag=tag, commit=commit, version=version, archive=archive, manifest=manifest)


class ReadOnlyArtifactTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="t02-readonly-test-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)

    def _prepare(self, fixture: Fixture, **overrides):
        out = self.tmp / "out"
        out.mkdir(exist_ok=True)
        work = self.tmp / "work"
        work.mkdir(exist_ok=True)
        kwargs = {
            "artifact_dir": fixture.root,
            "artifact_tar": None,
            "expected_tag": fixture.tag,
            "expected_commit": fixture.commit,
            "expected_version": fixture.version,
            "out_dir": out,
            "work_dir": work,
        }
        kwargs.update(overrides)
        return artifact.prepare_readonly_artifact(**kwargs)

    def test_valid_artifact_dir_and_tar(self) -> None:
        fixture = build_fixture(self.tmp / "artifact")
        prepared = self._prepare(fixture)
        self.assertEqual(prepared.mode, "artifact-dir")
        self.assertEqual(prepared.manifest["bundle"]["gatewayHostProgram"]["kind"], "bundled-lite-cli-sidecar")
        gui_record = next(
            record
            for record in fixture.manifest["files"]
            if record["path"] == "ProxyBot.app/Contents/MacOS/ProxyBot"
        )
        self.assertEqual(prepared.desktop_info["sha256"], gui_record["sha256"])
        self.assertTrue((prepared.extracted / "ProxyBot.app/Contents/MacOS/ProxyBot").is_file())
        tar_work = self.tmp / "work-tar"
        tar_work.mkdir()
        tar_out = self.tmp / "out-tar"
        tar_out.mkdir()
        prepared_tar = artifact.prepare_readonly_artifact(
            artifact_dir=None,
            artifact_tar=fixture.archive,
            expected_tag=fixture.tag,
            expected_commit=fixture.commit,
            expected_version=fixture.version,
            out_dir=tar_out,
            work_dir=tar_work,
        )
        self.assertEqual(prepared_tar.mode, "artifact-tar")
        self.assertTrue((prepared_tar.extracted / "ProxyBot.app/Contents/Resources/bin/proxybot").is_file())

    def test_rejects_commit_tag_version_mismatch(self) -> None:
        fixture = build_fixture(self.tmp / "artifact")
        cases = (
            {"expected_commit": "b" * 40},
            {"expected_tag": "desktop-v0.0.1-preview.6"},
            {"expected_tag": "desktop-v0.0.2-preview.5", "expected_version": "0.0.2"},
        )
        for overrides in cases:
            with self.subTest(overrides=overrides):
                with self.assertRaisesRegex(artifact.ReadOnlyArtifactError, "manifest|tag"):
                    self._prepare(fixture, **overrides)

    def test_rejects_archive_sha_tamper(self) -> None:
        fixture = build_fixture(self.tmp / "artifact")
        data = bytearray(fixture.archive.read_bytes())
        data[-1] ^= 0xFF
        fixture.archive.write_bytes(bytes(data))
        with self.assertRaisesRegex(artifact.ReadOnlyArtifactError, "archive sha256 differs"):
            self._prepare(fixture)

    def test_rejects_manifest_file_hash_mismatch(self) -> None:
        fixture = build_fixture(self.tmp / "artifact")
        manifest = json.loads((fixture.root / "release-manifest.json").read_text(encoding="utf-8"))
        for record in manifest["files"]:
            if record["path"] == "ProxyBot.app/Contents/MacOS/ProxyBot":
                record["sha256"] = "0" * 64
        (fixture.root / "release-manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
        with self.assertRaisesRegex(artifact.ReadOnlyArtifactError, "manifest file checksum mismatch"):
            self._prepare(fixture)

    def test_rejects_extra_and_unsafe_tar_members(self) -> None:
        extra = build_fixture(
            self.tmp / "artifact-extra",
            extra_members={"extra.txt": b"not in manifest\n"},
        )
        with self.assertRaisesRegex(artifact.ReadOnlyArtifactError, "not listed in manifest"):
            self._prepare(extra)
        unsafe = build_fixture(
            self.tmp / "artifact-unsafe",
            extra_members={"../escape.txt": b"escape\n"},
        )
        with self.assertRaisesRegex(artifact.ReadOnlyArtifactError, "unsafe archive member path"):
            self._prepare(unsafe)

    def test_rejects_non_executable_sidecar_mode(self) -> None:
        fixture = build_fixture(self.tmp / "artifact", sidecar_mode=0o644)
        with self.assertRaisesRegex(artifact.ReadOnlyArtifactError, "lost executable mode"):
            self._prepare(fixture)

    def test_rejects_wrong_architecture(self) -> None:
        fixture = build_fixture(
            self.tmp / "artifact",
            gui_bytes=_macho(cputype=0x01000007, tail=b"GUI"),
        )
        with self.assertRaisesRegex(artifact.ReadOnlyArtifactError, "GUI arm64 binary is not arm64"):
            self._prepare(fixture)

    def test_rejects_unisolated_output_dir(self) -> None:
        fixture = build_fixture(self.tmp / "artifact")
        with self.assertRaisesRegex(artifact.ReadOnlyArtifactError, "isolated"):
            self._prepare(fixture, out_dir=fixture.root)
        nested = fixture.root / "evidence"
        nested.mkdir()
        with self.assertRaisesRegex(artifact.ReadOnlyArtifactError, "isolated"):
            self._prepare(fixture, out_dir=nested)

    def test_mode_resolution_mutual_exclusion_and_old_mode(self) -> None:
        parser = argparse.ArgumentParser()
        old = SimpleNamespace(
            desktop_binary=Path("/bin/gui"),
            gateway_host_program=Path("/bin/sidecar"),
            artifact_dir=None,
            artifact_tar=None,
        )
        self.assertEqual(artifact.resolve_gate_mode(parser, old), "package")
        only_artifact = SimpleNamespace(
            desktop_binary=None,
            gateway_host_program=None,
            artifact_dir=Path("/artifact"),
            artifact_tar=None,
        )
        self.assertEqual(artifact.resolve_gate_mode(parser, only_artifact), "readonly")
        mixed = SimpleNamespace(
            desktop_binary=Path("/bin/gui"),
            gateway_host_program=None,
            artifact_dir=Path("/artifact"),
            artifact_tar=None,
        )
        with self.assertRaises(SystemExit):
            artifact.resolve_gate_mode(parser, mixed)
        both_new = SimpleNamespace(
            desktop_binary=None,
            gateway_host_program=None,
            artifact_dir=Path("/artifact"),
            artifact_tar=Path("/artifact/tar"),
        )
        with self.assertRaises(SystemExit):
            artifact.resolve_gate_mode(parser, both_new)

    def test_helper_has_no_packager_invocation(self) -> None:
        source = Path(artifact.__file__).read_text(encoding="utf-8")
        for marker in ("desktop_release_package.py", "desktop_release_inventory.py", "cargo build"):
            self.assertNotIn(marker, source)

    def _load_gate(self, filename: str):
        spec = importlib.util.spec_from_file_location(
            f"t02_gate_{filename.replace('-', '_').replace('.', '_')}", SCRIPT_DIR / filename
        )
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module

    def _first_gate_run(self, module, argv: list[str]) -> list[str]:
        class _StopRun(Exception):
            pass

        calls: list[list[str]] = []

        def spy(cmd, **kwargs):
            calls.append([str(part) for part in cmd])
            raise _StopRun()

        original_run = module.run
        original_argv = sys.argv
        module.run = spy
        sys.argv = [str(module.__file__), *argv]
        try:
            with self.assertRaises(_StopRun):
                module.main()
        finally:
            module.run = original_run
            sys.argv = original_argv
        self.assertTrue(calls)
        return calls[0]

    def test_gate_artifact_mode_never_calls_package_or_inventory(self) -> None:
        fixture = build_fixture(self.tmp / "artifact")
        for index, filename in enumerate(GATE_FILES):
            with self.subTest(gate=filename):
                module = self._load_gate(filename)
                out = self.tmp / f"gate-out-{index}"
                out.mkdir()
                argv = [
                    "--artifact-dir",
                    str(fixture.root),
                    "--base-commit",
                    fixture.commit,
                    "--output-dir",
                    str(out),
                    "--tag",
                    fixture.tag,
                    "--version",
                    fixture.version,
                ]
                if filename == "min55-wg-profile-gate.py":
                    argv.extend(["--tested-commit", fixture.commit])
                command = self._first_gate_run(module, argv)
                joined = " ".join(command)
                self.assertIn("desktop_community_release_policy.py", joined)
                self.assertIn("verify-artifact", joined)
                self.assertNotIn("desktop_release_package.py", joined)
                self.assertNotIn("desktop_release_inventory.py", joined)

    def test_gate_old_mode_still_starts_inventory_packaging_path(self) -> None:
        gui = self.tmp / "fake-gui"
        sidecar = self.tmp / "fake-sidecar"
        gui.write_bytes(_macho(tail=b"GUI"))
        sidecar.write_bytes(_macho(tail=b"SIDECAR"))
        gui.chmod(0o755)
        sidecar.chmod(0o755)
        for index, filename in enumerate(GATE_FILES):
            with self.subTest(gate=filename):
                module = self._load_gate(filename)
                out = self.tmp / f"gate-old-out-{index}"
                out.mkdir()
                argv = [
                    "--desktop-binary",
                    str(gui),
                    "--gateway-host-program",
                    str(sidecar),
                    "--base-commit",
                    "a" * 40,
                    "--output-dir",
                    str(out),
                    "--tag",
                    "desktop-v0.0.1-preview.5",
                    "--version",
                    "0.0.1",
                ]
                if filename == "min55-wg-profile-gate.py":
                    argv.extend(["--tested-commit", "a" * 40])
                command = self._first_gate_run(module, argv)
                self.assertIn("desktop_release_inventory.py", " ".join(command))

    def test_d6j_gate_readonly_never_calls_package_or_inventory(self) -> None:
        fixture = build_fixture(self.tmp / "artifact")
        module = self._load_gate("d6j-preview-install-gate.py")
        out = self.tmp / "d6j-readonly-out"
        out.mkdir()
        command = self._first_gate_run(module, [
            "--artifact-dir", str(fixture.root),
            "--output-dir", str(out),
            "--commit", fixture.commit,
            "--tag", fixture.tag,
            "--version", fixture.version,
        ])
        joined = " ".join(command)
        self.assertIn("d6j-preview-install.py", joined)
        self.assertIn("verify", joined)
        self.assertNotIn("desktop_release_package.py", joined)
        self.assertNotIn("desktop_release_inventory.py", joined)
        self.assertFalse((fixture.root / "ProxyBot.app").exists())

    def test_d6j_gate_old_mode_starts_inventory_packaging_path(self) -> None:
        gui = self.tmp / "fake-gui"
        sidecar = self.tmp / "fake-sidecar"
        gui.write_bytes(_macho(tail=b"GUI"))
        sidecar.write_bytes(_macho(tail=b"SIDECAR"))
        gui.chmod(0o755)
        sidecar.chmod(0o755)
        module = self._load_gate("d6j-preview-install-gate.py")
        out = self.tmp / "d6j-package-out"
        out.mkdir()
        command = self._first_gate_run(module, [
            "--binary", str(gui),
            "--gateway-host-program", str(sidecar),
            "--output-dir", str(out),
            "--commit", "a" * 40,
            "--tag", "desktop-v0.0.1-preview.5",
            "--version", "0.0.1",
        ])
        self.assertIn("desktop_release_inventory.py", " ".join(command))

    def test_d6j_gate_mode_validation(self) -> None:
        module = self._load_gate("d6j-preview-install-gate.py")
        out = self.tmp / "d6j-bad-out"
        common = ["--output-dir", str(out), "--commit", "a" * 40]
        tag_version = ["--tag", "desktop-v0.0.1-preview.5", "--version", "0.0.1"]
        bad_cases = (
            ["--artifact-dir", "/tmp/a", "--binary", "/bin/gui", *tag_version],
            ["--artifact-dir", "/tmp/a", "--artifact-tar", "/tmp/a/x.tar", *tag_version],
            [*tag_version],
            ["--artifact-dir", "/tmp/a"],
        )
        for extra in bad_cases:
            with self.subTest(args=extra):
                original_argv = sys.argv
                sys.argv = [str(module.__file__), *extra, *common]
                try:
                    with redirect_stderr(io.StringIO()):
                        with self.assertRaises(SystemExit):
                            module.main()
                finally:
                    sys.argv = original_argv

    def test_d6j_normal_window_protocol_builders(self) -> None:
        module = self._load_gate("d6j-preview-install-gate.py")
        env = module.build_normal_window_env(
            profile=Path("/tmp/iso-profile"),
            launch_home=Path("/tmp/iso-home"),
            tmp_dir=Path("/tmp/iso-tmp"),
            proxy_port=55400,
            transparent_port=55401,
            status_file=Path("/tmp/iso-status.json"),
            exit_after_ms=20000,
        )
        for key in module.ISOLATION_ENV_KEYS:
            self.assertIn(key, env)
        self.assertEqual(env["PB2_SPIKE_EXIT_AFTER_MS"], "20000")
        self.assertEqual(env["PB2_DATA_DIR"], "/tmp/iso-profile")
        self.assertEqual(env["HOME"], "/tmp/iso-home")
        self.assertEqual(env["TMPDIR"], "/tmp/iso-tmp")
        self.assertNotIn("PROXYBOT_GATEWAY_HOST_PROGRAM", env)
        self.assertNotIn(env["PB2_PROXY_PORT"], {"8088", "8089", "8090"})
        self.assertNotIn(env["PB2_TRANSPARENT_PORT"], {"8088", "8089", "8090"})
        app = Path("/tmp/apps/ProxyBot.app")
        cmd = module.build_open_command(
            app=app,
            env_extra=env,
            stdout_log=Path("/tmp/open-out.log"),
            stderr_log=Path("/tmp/open-err.log"),
        )
        self.assertNotIn("--args", cmd)
        for forbidden in ("--snap", "--tree", "--script", "--realtime", "--settle"):
            self.assertNotIn(forbidden, cmd)
        for key in module.ISOLATION_ENV_KEYS:
            self.assertIn(f"{key}={env[key]}", cmd)
        self.assertEqual(cmd[-2:], ["-a", str(app)])
        preflight = module.build_open_command(
            app=app,
            env_extra={**env, "DYLD_PRINT_ENV": "1"},
            stdout_log=Path("/tmp/pre-out.log"),
            stderr_log=Path("/tmp/pre-err.log"),
            extra_args=("--help",),
        )
        self.assertEqual(preflight[-2:], ["--args", "--help"])
        self.assertIn("DYLD_PRINT_ENV=1", preflight)

    def test_d6j_preflight_raw_environment_is_consumed_then_deleted(self) -> None:
        module = self._load_gate("d6j-preview-install-gate.py")
        raw_stdout = self.tmp / "preflight-stdout.raw"
        raw_stderr = self.tmp / "preflight-stderr.raw"
        stdout_proof = "usage: <app> [window]\nDYLD_PRINT_ENV=1\nPB2_BIND_LOOPBACK=1\n"
        stderr_proof = (
            "dyld[1]: HOME=/var/folders/aa/T/proxybot-d6j-fixture/launch-home\n"
            "dyld[1]: TOKEN=do-not-persist\n"
            "dyld[1]: PB2_SPIKE_STATUS_FILE=/private/tmp/proxybot-d6j-fixture/status.json\n"
        )
        raw_stdout.write_text(stdout_proof, encoding="utf-8")
        raw_stderr.write_text(stderr_proof, encoding="utf-8")
        proc = SimpleNamespace(stdout="open stdout\n", stderr="open stderr\n")

        consumed = module.consume_preflight_output(proc, raw_stdout, raw_stderr)

        self.assertIn("usage: <app>", consumed)
        self.assertIn("PB2_BIND_LOOPBACK=1", consumed)
        self.assertIn("HOME=/var/folders/aa/T/proxybot-d6j-fixture/launch-home", consumed)
        self.assertIn("TOKEN=do-not-persist", consumed)
        self.assertFalse(raw_stdout.exists())
        self.assertFalse(raw_stderr.exists())

    def test_d6j_preflight_capture_is_outside_evidence_tree(self) -> None:
        source = (SCRIPT_DIR / "d6j-preview-install-gate.py").read_text(encoding="utf-8")
        self.assertIn('preflight_stdout = work / "preflight-stdout.raw"', source)
        self.assertIn('preflight_stderr = work / "preflight-stderr.raw"', source)
        self.assertNotIn('launch_dir / "preflight-stdout.log"', source)
        self.assertNotIn('launch_dir / "preflight-stderr.log"', source)

    def test_d6j_gate_source_has_no_rune_launch_args(self) -> None:
        source = (SCRIPT_DIR / "d6j-preview-install-gate.py").read_text(encoding="utf-8")
        self.assertIn("PB2_SPIKE_EXIT_AFTER_MS", source)
        self.assertIn("--artifact-dir", source)
        self.assertNotIn('"--snap"', source)
        self.assertNotIn('"--tree"', source)
        self.assertNotIn('"--script"', source)


if __name__ == "__main__":
    unittest.main()
