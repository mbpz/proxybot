#!/usr/bin/env python3
"""Lightweight regression tests for root Gateway CI evidence sanitization."""

from __future__ import annotations

import stat
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gateway_root_validation_artifact as artifact  # noqa: E402


REPO_ROOT = Path(__file__).resolve().parents[2]
FAKE_HANDOFF_TOKEN = "v1." + ("A" * 32) + "." + ("B" * 32)
FAKE_PRIVATE_KEY = (
    "-----BEGIN OPENSSH PRIVATE KEY-----\n"
    "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAAB\n"
    "-----END OPENSSH PRIVATE KEY-----"
)
FAKE_JWT = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signaturevalue"


def _secret_run_text() -> str:
    return "\n".join(
        [
            "PASS: initial capability probe",
            "CAPABILITY_RESULT: PASS",
            "TEST COMPLETE PASS=22 FAIL=0",
            "PASS=54 FAIL=0",
            "TUN_FORWARD_SMOKE_RESULT: PASS",
            "VALIDATION_RESULT: PASS",
            "cleanup finished (owned=1); logs: /tmp/example",
            f"Authorization: Bearer {FAKE_HANDOFF_TOKEN}",
            f"X-ProxyBot-Handoff: {FAKE_HANDOFF_TOKEN}",
            f'{{"X-ProxyBot-Handoff": "{FAKE_HANDOFF_TOKEN}", "key": "handoff-key-material"}}',
            "request https://alice:s3cr3t@example.com/path?token=query-secret&keep=1",
            "PrivateKey = wireguard-private-material",
            "PresharedKey = wireguard-preshared-material",
            "token=plain-secret token-material",
            f"jwt {FAKE_JWT}",
            "github ghp_" + ("a" * 36),
            "aws AKIA" + ("A" * 16),
            "PASS: preserve normal evidence version v1.14.4",
            FAKE_PRIVATE_KEY,
        ]
    ) + "\n"


class ArtifactExportTests(unittest.TestCase):
    def test_export_allowlists_redacts_and_verifies_evidence(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "raw"
            destination = root / "artifact"
            source.mkdir()
            (source / "run.log").write_text(_secret_run_text(), encoding="utf-8")
            (source / "cleanup.log").write_text(
                "cleanup finished (owned=1)\n", encoding="utf-8"
            )
            (source / "gateway-launchd-test.out").write_text(
                "TEST COMPLETE PASS=22 FAIL=0\n", encoding="utf-8"
            )
            (source / "singbox-version.txt").write_text(
                "sing-box version v1.14.4\n", encoding="utf-8"
            )
            (source / "tun-pcap-smoke.log").write_text(
                "TUN_PCAP_SMOKE: PASS linktype=DLT_NULL packet_observed=true\n"
                "TUN_PCAP_SMOKE_RESULT: PASS\n",
                encoding="utf-8",
            )
            (source / "tun-ipv6-smoke.log").write_text(
                "TUN_IPV6_SMOKE: PASS\nTUN_IPV6_SMOKE_RESULT: PASS\n",
                encoding="utf-8",
            )
            (source / "ipv6-probe.log").write_text(
                "iface=en0\nusable_global_or_ula=1\n", encoding="utf-8"
            )
            (source / "ipv6-gateway-inject.log").write_text(
                "TUN_IPV6_SMOKE: PASS\n", encoding="utf-8"
            )
            (source / "forward-gateway-inject.log").write_text(
                "TUN_FORWARD_SMOKE: PASS\nTUN_FORWARD_SMOKE_RESULT: PASS\n",
                encoding="utf-8",
            )
            (source / "forward-gateway-dns.log").write_text(
                "TUN_FORWARD_SMOKE: PASS\nTUN_FORWARD_SMOKE_RESULT: PASS\n",
                encoding="utf-8",
            )
            (source / "forward-gateway-block-quic.log").write_text(
                "TUN_FORWARD_SMOKE: PASS\nTUN_FORWARD_SMOKE_RESULT: PASS\n",
                encoding="utf-8",
            )
            (source / "forward-gateway-quic-direct.log").write_text(
                "TUN_FORWARD_SMOKE: PASS\nTUN_FORWARD_SMOKE_RESULT: PASS\n",
                encoding="utf-8",
            )
            (source / "forward-gateway-ipv6.log").write_text(
                "TUN_IPV6_SMOKE: PASS\nTUN_IPV6_SMOKE_RESULT: PASS\n",
                encoding="utf-8",
            )
            (source / "forward-gateway-icmp.log").write_text(
                "TUN_ICMP_SMOKE: PASS\nTUN_ICMP_SMOKE_RESULT: PASS\n",
                encoding="utf-8",
            )
            (source / "initial-forwarding6").write_text("0\n", encoding="utf-8")
            (source / "recovery-stop-first.log").write_text(
                "injected stop failed as expected\n", encoding="utf-8"
            )
            (source / "launchd-test-logs").mkdir()
            (source / "launchd-test-logs" / "run.log").write_text(
                "launchd PASS=22 FAIL=0\n", encoding="utf-8"
            )
            (source / "unexpected.log").write_text(
                "not allowlisted\n", encoding="utf-8"
            )

            raw_state = source / "gateway-state-after-launchd"
            instances = raw_state / "instances" / "instance-1"
            instances.mkdir(parents=True)
            (raw_state / "state.json").write_text(
                '{"instance_id":"instance-1","supervisor_pid":42,"singbox_pid":43}\n',
                encoding="utf-8",
            )
            (instances / "singbox.json").write_text(
                '{"outbound":{"X-ProxyBot-Handoff":"'
                + FAKE_HANDOFF_TOKEN
                + '"}}\n',
                encoding="utf-8",
            )
            (instances / "gateway-handoff.json").write_text(
                '{"key":"handoff-key-material"}\n', encoding="utf-8"
            )
            (instances / "private.key").write_text(
                FAKE_PRIVATE_KEY + "\n", encoding="utf-8"
            )

            stats = artifact.export_artifact(source, destination)
            self.assertGreater(stats["redactions"], 0)
            verified = artifact.verify_artifact(destination)
            self.assertEqual(verified["files"], stats["files"] + 2)

            exported = sorted(
                path.relative_to(destination).as_posix()
                for path in destination.rglob("*")
                if path.is_file()
            )
            self.assertEqual(
                exported,
                [
                    "cleanup.log",
                    "forward-gateway-block-quic.log",
                    "forward-gateway-dns.log",
                    "forward-gateway-icmp.log",
                    "forward-gateway-inject.log",
                    "forward-gateway-ipv6.log",
                    "forward-gateway-quic-direct.log",
                    "gateway-launchd-test.out",
                    "initial-forwarding6",
                    "ipv6-gateway-inject.log",
                    "ipv6-probe.log",
                    "launchd-test-logs/run.log",
                    "recovery-stop-first.log",
                    "run.log",
                    "sanitized-manifest.sha256",
                    "singbox-version.txt",
                    "tun-ipv6-smoke.log",
                    "tun-pcap-smoke.log",
                    "validation-summary.txt",
                ],
            )
            self.assertNotIn("unexpected.log", exported)
            for rel in exported:
                self.assertNotIn(rel, {
                    "state.json",
                    "singbox.json",
                    "gateway-handoff.json",
                    "private.key",
                })
                self.assertNotIn("gateway-state", rel)
                self.assertNotIn("instances", rel)

            all_text = "\n".join(
                (destination / rel).read_text(encoding="utf-8") for rel in exported
            )
            for secret in (
                FAKE_HANDOFF_TOKEN,
                "handoff-key-material",
                "s3cr3t",
                "query-secret",
                "wireguard-private-material",
                "wireguard-preshared-material",
                "plain-secret",
                FAKE_JWT,
                "ghp_" + ("a" * 36),
                "AKIA" + ("A" * 16),
                "BEGIN OPENSSH PRIVATE KEY",
                "b3BlbnNzaC1rZXktdjEAAAAABG5vbmU",
            ):
                self.assertNotIn(secret, all_text)
            self.assertIn("v1.14.4", all_text)
            self.assertIn("CAPABILITY_RESULT: PASS", all_text)
            self.assertIn("TEST COMPLETE PASS=22 FAIL=0", all_text)
            self.assertIn("PASS=54 FAIL=0", all_text)
            self.assertIn("VALIDATION_RESULT: PASS", all_text)
            summary = (destination / artifact.SUMMARY_NAME).read_text(encoding="utf-8")
            self.assertIn("raw_gateway_state_included: no", summary)
            self.assertIn("TUN_FORWARD_SMOKE_RESULT: PASS", summary)
            self.assertIn("recorded_pass_lines: 2", summary)
            self.assertIn("recorded_fail_lines: 0", summary)

            for path in destination.rglob("*"):
                mode = stat.S_IMODE(path.stat().st_mode)
                if path.is_dir():
                    self.assertEqual(mode, 0o755)
                else:
                    self.assertEqual(mode, 0o644)

    def test_redaction_is_idempotent_and_does_not_redact_normal_version(self) -> None:
        redacted, count = artifact.redact_text(_secret_run_text())
        self.assertGreater(count, 0)
        redacted_again, _ = artifact.redact_text(redacted)
        self.assertEqual(redacted, redacted_again)
        normal = "sing-box version v1.14.4\nPASS=54 FAIL=0\nVALIDATION_RESULT: PASS\n"
        unchanged, matches = artifact.redact_text(normal)
        self.assertEqual(unchanged, normal)
        self.assertEqual(matches, 0)

    def test_missing_source_still_exports_safe_summary(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            destination = root / "artifact"
            stats = artifact.export_artifact(root / "missing", destination)
            self.assertEqual(stats["files"], 0)
            verified = artifact.verify_artifact(destination)
            self.assertEqual(verified["files"], 2)
            summary = (destination / artifact.SUMMARY_NAME).read_text(encoding="utf-8")
            self.assertIn("source_log_dir: missing", summary)
            self.assertIn("(none recorded)", summary)

    def test_verifier_rejects_unredacted_content_even_with_valid_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "raw"
            destination = root / "artifact"
            source.mkdir()
            (source / "cleanup.log").write_text("cleanup ok\n", encoding="utf-8")
            artifact.export_artifact(source, destination)
            (destination / "cleanup.log").write_text(
                "Authorization: Bearer residual-secret\n", encoding="utf-8"
            )
            files = artifact._walk_regular_files(destination)
            artifact._write_manifest(
                destination,
                [rel for rel in files if rel != artifact.MANIFEST_NAME],
            )
            with self.assertRaisesRegex(ValueError, "residual secret-like"):
                artifact.verify_artifact(destination)

    def test_verifier_rejects_raw_state_tree(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "raw"
            destination = root / "artifact"
            source.mkdir()
            (source / "cleanup.log").write_text("cleanup ok\n", encoding="utf-8")
            artifact.export_artifact(source, destination)
            raw = destination / "gateway-state-after-launchd" / "instances" / "x"
            raw.mkdir(parents=True)
            (raw / "state.json").write_text("{}\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "raw state directory"):
                artifact.verify_artifact(destination)

    def test_symlinked_allowlisted_source_is_rejected_and_destination_removed(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "raw"
            destination = root / "artifact"
            source.mkdir()
            outside = root / "outside.log"
            outside.write_text("secret material from outside\n", encoding="utf-8")
            (source / "run.log").symlink_to(outside)
            with self.assertRaisesRegex(ValueError, "refusing symlink"):
                artifact.export_artifact(source, destination)
            self.assertFalse(destination.exists())

    def test_existing_destination_and_invalid_owner_are_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "raw"
            destination = root / "artifact"
            source.mkdir()
            destination.mkdir()
            with self.assertRaisesRegex(ValueError, "destination already exists"):
                artifact.export_artifact(source, destination)
        with self.assertRaisesRegex(ValueError, "numeric UID:GID"):
            artifact.parse_owner("runner")
        self.assertEqual(artifact.parse_owner("501:20"), (501, 20))

    def test_workflow_uploads_only_sanitized_runner_owned_artifact(self) -> None:
        workflow = (
            REPO_ROOT / ".github/workflows/gateway-root-validation.yml"
        ).read_text(encoding="utf-8")
        self.assertIn(
            "path: ${{ runner.temp }}/proxybot-gateway-root-artifact", workflow
        )
        self.assertNotIn(
            "path: ${{ runner.temp }}/proxybot-gateway-root\n", workflow
        )
        self.assertIn("if-no-files-found: error", workflow)
        self.assertIn("gateway_root_validation_artifact.py", workflow)
        self.assertIn("--owner \"$(id -u):$(id -g)\"", workflow)
        self.assertIn(": > \"$LOG/cleanup.log\"", workflow)
        self.assertIn("exit \"$cleanup_failed\"", workflow)
        self.assertIn("sudo -n rm -rf \"$LOG\"", workflow)
        self.assertIn("steps.sanitize.outcome == 'success'", workflow)
        self.assertNotIn("if-no-files-found: warn", workflow)

    def test_validation_script_never_copies_raw_gateway_state_into_logs(self) -> None:
        script = (
            REPO_ROOT / ".github/scripts/gateway-root-validation.sh"
        ).read_text(encoding="utf-8")
        for forbidden in (
            "gateway-state-after-launchd",
            "gateway-state-before-injection",
            "gateway-state-cleanup",
            "cp -R /tmp/proxybot-gateway",
            'cat "$STATE_FILE"',
        ):
            self.assertNotIn(forbidden, script)
        self.assertIn("cp \"$LATEST_LAUNCHD/run.log\"", script)

    def test_validation_script_wires_forward_probe_into_pf_heartbeat_phase(self) -> None:
        script = (
            REPO_ROOT / ".github/scripts/gateway-root-validation.sh"
        ).read_text(encoding="utf-8")
        workflow = (
            REPO_ROOT / ".github/workflows/gateway-root-validation.yml"
        ).read_text(encoding="utf-8")
        self.assertIn("forward_gateway_inject_check()", script)
        self.assertIn("forward_gateway_dns_check()", script)
        self.assertIn("forward_gateway_quic_direct_check()", script)
        self.assertIn("forward_gateway_block_quic_check()", script)
        self.assertIn("forward_gateway_ipv6_check()", script)
        self.assertIn("forward_gateway_icmp_check()", script)
        self.assertIn('target_tun="$(state_field tun 2>/dev/null || true)"', script)
        self.assertIn('--target-tun "$target_tun" --target-peer 10.255.0.2', script)
        self.assertIn("forward-gateway-inject.log", script)
        self.assertIn("forward-gateway-dns.log", script)
        self.assertIn("forward-gateway-quic-direct.log", script)
        self.assertIn("forward-gateway-block-quic.log", script)
        self.assertIn("forward-gateway-ipv6.log", script)
        self.assertIn("forward-gateway-icmp.log", script)
        self.assertIn("com.apple/proxybot-forward-smoke", script)
        self.assertIn("com.apple/proxybot-forward-smoke", workflow)
        self.assertLess(
            script.index('assert_running_healthy "pf-heartbeat"'),
            script.index('forward_gateway_inject_check "pf-heartbeat"'),
        )
        self.assertLess(
            script.index('ipv6_gateway_inject_check "pf-heartbeat"'),
            script.index('forward_gateway_inject_check "pf-heartbeat"'),
        )
        self.assertLess(
            script.index('ipv6_gateway_inject_check "pf-heartbeat"'),
            script.index('forward_gateway_ipv6_check "pf-heartbeat"'),
        )
        self.assertLess(
            script.index('forward_gateway_ipv6_check "pf-heartbeat"'),
            script.index('forward_gateway_icmp_check "pf-heartbeat"'),
        )
        self.assertLess(
            script.index('forward_gateway_inject_check "pf-heartbeat"'),
            script.index('forward_gateway_dns_check "pf-heartbeat"'),
        )
        self.assertLess(
            script.index('forward_gateway_dns_check "pf-heartbeat"'),
            script.index('forward_gateway_quic_direct_check "pf-heartbeat"'),
        )
        self.assertIn("start_singbox_block_quic_profile", script)
        self.assertIn('--block-quic \\', script)
        self.assertLess(
            script.index('forward_gateway_block_quic_check "block-quic"'),
            script.index('section "E. PF enable reference ownership'),
        )


if __name__ == "__main__":
    unittest.main()
