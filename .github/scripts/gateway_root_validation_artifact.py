#!/usr/bin/env python3
"""Export and verify sanitized evidence for the root Gateway validation.

The validation job runs as root and deliberately creates private runtime state
(sing-box configs, handoff tokens, launchd state, etc.). Those files must never
be uploaded directly. This helper copies only an explicit allowlist of
diagnostic logs, redacts credential-like material, verifies that no residual
secret or raw runtime state remains, and gives the output to the unprivileged
runner user for ``actions/upload-artifact``.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import re
import shutil
import stat
import sys
from pathlib import Path
from typing import Iterable


# Keep this explicit: new validation logs must be reviewed before they can enter
# an artifact. In particular, never add state.json, singbox.json, handoff keys,
# sing-box instance directories or any raw gateway state tree.
ALLOWED_SOURCE_FILES = frozenset(
    {
        "cleanup-owned",
        "cleanup.log",
        "crates-test.log",
        "default-route.log",
        "final-status.log",
        "forward-gateway-block-quic.log",
        "forward-gateway-dns.log",
        "forward-gateway-inject.log",
        "forward-gateway-icmp.log",
        "forward-gateway-ipv6.log",
        "forward-gateway-quic-direct.log",
        "gateway-launchd-test.out",
        "initial-forwarding",
        "initial-forwarding6",
        "ipv6-gateway-inject.log",
        "ipv6-probe.log",
        "launchctl-probe.log",
        "os-probe.txt",
        "pf-anchor-probe.log",
        "pf-enable-probe.log",
        "pf-info.log",
        "pf-info-enabled-probe.log",
        "pf-probe.conf",
        "pf-release-probe.log",
        "proxybot-server.log",
        "proxybot-server.pid",
        "proxybot-version.txt",
        "run.log",
        "singbox-go-version.txt",
        "singbox-revision.txt",
        "singbox-version.log",
        "singbox-version.txt",
        "sudo-probe.txt",
        "tun-probe.log",
        "tun-pcap-smoke.log",
        "tun-ipv6-smoke.log",
        "wireguard-peer-matrix.json",
        "wireguard-peer-matrix.log",
    }
)
ALLOWED_NESTED_FILES = frozenset({"launchd-test-logs/run.log"})
RECOVERY_OR_CRASH_LOG = re.compile(r"^(?:recovery|crash)-[a-z0-9-]+\.log$")

SUMMARY_NAME = "validation-summary.txt"
MANIFEST_NAME = "sanitized-manifest.sha256"
REDACTION_MARKER = "[REDACTED]"

FORBIDDEN_OUTPUT_NAMES = re.compile(
    r"(?i)^(?:state\.json|singbox\.json|gateway-handoff\.json|handoff\.json|"
    r".+\.(?:key|pem|p12|pfx))$"
)
FORBIDDEN_OUTPUT_DIRS = re.compile(r"^(?:gateway-state-.*|instances)$")

PRIVATE_KEY_BLOCK = re.compile(
    r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
    re.DOTALL,
)
PRIVATE_KEY_MARKER = re.compile(
    r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----|-----END [A-Z0-9 ]*PRIVATE KEY-----"
)
AUTH_HEADER = re.compile(
    r"(?i)(\b(?:authorization|proxy-authorization|x-proxybot-handoff|cookie|set-cookie)"
    r"\s*:\s*)[^\r\n]+"
)
WIREGUARD_KEY = re.compile(
    r"(?im)^\s*(privatekey|presharedkey)\s*=\s*.*$"
)
SECRET_ASSIGNMENT = re.compile(
    r"""(?i)(["']?(?:private[_-]?key|pre[_-]?shared[_-]?key|preshared[_-]?key|psk|
    password|passwd|secret|client[_-]?secret|access[_-]?token|refresh[_-]?token|
    token|api[_-]?key|apikey|authorization|proxy[_-]?authorization|
    x-proxybot-handoff|key)["']?\s*[:=]\s*)
    (?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\[REDACTED\]|[^\s,&}\]]+)""",
    re.VERBOSE,
)
URL_CREDENTIALS = re.compile(
    r"([A-Za-z][A-Za-z0-9+.-]*://)[^/\s:@]+:[^/\s@]+@"
)
QUERY_SECRET = re.compile(
    r"(?i)([?&](?:access_token|api_key|apikey|auth|key|password|passwd|"
    r"secret|sig|signature|token)=)[^&\s\"'<>]+"
)
KNOWN_TOKEN_PATTERNS = (
    re.compile(r"\bgh[pousr]_[A-Za-z0-9_]{20,}\b"),
    re.compile(r"\bgithub_pat_[A-Za-z0-9_]{20,}\b"),
    re.compile(r"\bAKIA[0-9A-Z]{16}\b"),
    re.compile(r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b"),
    # A real handoff token is v1.<long payload>.<long tag>; require long
    # segments so normal versions such as v1.14.4 are preserved as evidence.
    re.compile(r"\bv1\.[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}\b"),
    re.compile(r"\bxox[abprs]-[A-Za-z0-9-]{10,}\b"),
)
ANSI_ESCAPE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
RAW_STATE_FIELDS = ("instance_id", "supervisor_pid", "singbox_pid")


def _is_allowed_source_rel(rel: str) -> bool:
    if rel in ALLOWED_SOURCE_FILES or rel in ALLOWED_NESTED_FILES:
        return True
    return "/" not in rel and bool(RECOVERY_OR_CRASH_LOG.fullmatch(rel))


def _safe_source_file(source: Path, rel: str) -> Path | None:
    """Return an allowlisted regular source file without following symlinks."""
    current = source
    for part in rel.split("/"):
        current = current / part
        try:
            mode = os.lstat(current).st_mode
        except FileNotFoundError:
            return None
        if stat.S_ISLNK(mode):
            raise ValueError(f"refusing symlink in source evidence: {rel}")
        if part != rel.split("/")[-1]:
            if not stat.S_ISDIR(mode):
                return None
    if not stat.S_ISREG(os.lstat(current).st_mode):
        return None
    return current


def _iter_source_files(source: Path) -> list[str]:
    if not source.exists() and not source.is_symlink():
        return []
    if source.is_symlink() or not source.is_dir():
        raise ValueError(f"source log directory is not a real directory: {source}")

    candidates: set[str] = set(ALLOWED_NESTED_FILES)
    for entry in source.iterdir():
        if _is_allowed_source_rel(entry.name):
            candidates.add(entry.name)

    selected: list[str] = []
    for rel in sorted(candidates):
        if _safe_source_file(source, rel) is not None:
            selected.append(rel)
    return selected


def _sub(pattern: re.Pattern[str], replacement: str, text: str) -> tuple[str, int]:
    return pattern.subn(replacement, text)


def redact_text(text: str) -> tuple[str, int]:
    """Redact credential-like values; return text and substitution count."""
    matches = 0

    text, count = PRIVATE_KEY_BLOCK.subn("[REDACTED PRIVATE KEY]", text)
    matches += count
    text, count = _sub(PRIVATE_KEY_MARKER, "[REDACTED PRIVATE KEY]", text)
    matches += count
    text, count = _sub(AUTH_HEADER, rf"\1{REDACTION_MARKER}", text)
    matches += count
    text, count = _sub(WIREGUARD_KEY, r"\1 = [REDACTED]", text)
    matches += count
    text, count = _sub(SECRET_ASSIGNMENT, rf"\1{REDACTION_MARKER}", text)
    matches += count
    text, count = _sub(URL_CREDENTIALS, rf"\1{REDACTION_MARKER}@", text)
    matches += count
    text, count = _sub(QUERY_SECRET, rf"\1{REDACTION_MARKER}", text)
    matches += count
    for pattern in KNOWN_TOKEN_PATTERNS:
        text, count = _sub(pattern, "[REDACTED]", text)
        matches += count
    return text, matches


def _summary_lines(run_text: str) -> list[str]:
    markers = (
        "CAPABILITY_RESULT:",
        "CLEANUP_OWNED:",
        "CLEANUP_SKIPPED:",
        "TEST COMPLETE PASS=",
        "TUN_PCAP_SMOKE_RESULT:",
        "TUN_IPV6_SMOKE_RESULT:",
        "TUN_FORWARD_SMOKE_RESULT:",
        "TUN_ICMP_SMOKE_RESULT:",
        "VALIDATION_RESULT:",
        "cleanup finished",
    )
    selected: list[str] = []
    for raw in run_text.splitlines():
        line = ANSI_ESCAPE.sub("", raw).strip()
        if any(marker in line for marker in markers) or re.fullmatch(
            r"PASS=\d+ FAIL=\d+", line
        ):
            if line not in selected:
                selected.append(line)
    return selected


def _write_summary(
    destination: Path,
    source_present: bool,
    exported_files: list[str],
    run_text: str,
    redaction_matches: int,
) -> None:
    pass_lines = sum(
        1 for line in run_text.splitlines() if line.strip().startswith("PASS:")
    )
    fail_lines = sum(
        1 for line in run_text.splitlines() if line.strip().startswith("FAIL:")
    )
    lines = [
        "root Gateway validation sanitized evidence",
        f"source_log_dir: {'present' if source_present else 'missing'}",
        f"exported_files: {len(exported_files)}",
        f"redaction_matches: {redaction_matches}",
        f"recorded_pass_lines: {pass_lines}",
        f"recorded_fail_lines: {fail_lines}",
        "",
        "key validation markers (from redacted run.log):",
    ]
    markers = _summary_lines(run_text)
    if markers:
        lines.extend(f"  {line}" for line in markers)
    else:
        lines.append("  (none recorded)")
    lines.extend(
        [
            "",
            "raw_gateway_state_included: no",
            "notes: only allowlisted, redacted diagnostic files are exported",
        ]
    )
    (destination / SUMMARY_NAME).write_text("\n".join(lines) + "\n", encoding="utf-8")


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _write_manifest(destination: Path, files: Iterable[str]) -> None:
    lines = ["# sha256  relative-path"]
    for rel in sorted(files):
        lines.append(f"{_sha256(destination / rel)}  {rel}")
    (destination / MANIFEST_NAME).write_text(
        "\n".join(lines) + "\n", encoding="utf-8"
    )


def _walk_regular_files(root: Path) -> list[str]:
    if root.is_symlink() or not root.is_dir():
        raise ValueError(f"artifact is not a real directory: {root}")
    files: list[str] = []
    for dirpath, dirnames, filenames in os.walk(root, followlinks=False):
        base = Path(dirpath)
        for name in list(dirnames):
            path = base / name
            if FORBIDDEN_OUTPUT_DIRS.fullmatch(name):
                raise ValueError(f"raw state directory present: {path.relative_to(root)}")
            if path.is_symlink():
                raise ValueError(f"symlink directory present: {path.relative_to(root)}")
        for name in filenames:
            path = base / name
            rel = path.relative_to(root).as_posix()
            if FORBIDDEN_OUTPUT_NAMES.fullmatch(name) or any(
                FORBIDDEN_OUTPUT_DIRS.fullmatch(part) for part in Path(rel).parts[:-1]
            ):
                raise ValueError(f"forbidden raw state or key file present: {rel}")
            mode = os.lstat(path).st_mode
            if stat.S_ISLNK(mode) or not stat.S_ISREG(mode):
                raise ValueError(f"non-regular artifact entry present: {rel}")
            files.append(rel)
    return sorted(files)


def _verify_manifest(root: Path, files: list[str]) -> None:
    manifest = root / MANIFEST_NAME
    if not manifest.is_file():
        raise ValueError(f"missing manifest: {MANIFEST_NAME}")
    listed: dict[str, str] = {}
    for line in manifest.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        digest, separator, rel = line.partition("  ")
        if not separator or not re.fullmatch(r"[0-9a-f]{64}", digest) or not rel:
            raise ValueError("malformed sanitized manifest entry")
        listed[rel] = digest
    actual = set(files) - {MANIFEST_NAME}
    if actual != set(listed):
        raise ValueError("sanitized manifest file list does not match artifact")
    for rel, digest in listed.items():
        if _sha256(root / rel) != digest:
            raise ValueError(f"sanitized manifest hash mismatch: {rel}")


def verify_artifact(destination: Path) -> dict[str, int]:
    """Verify allowlist shape, manifest integrity and residual-secret safety."""
    files = _walk_regular_files(destination)
    allowed_output = set(ALLOWED_SOURCE_FILES) | set(ALLOWED_NESTED_FILES)
    for rel in files:
        if rel in {SUMMARY_NAME, MANIFEST_NAME}:
            continue
        if rel not in allowed_output and not _is_allowed_source_rel(rel):
            raise ValueError(f"unexpected artifact entry present: {rel}")
    _verify_manifest(destination, files)
    for rel in files:
        text = (destination / rel).read_text(encoding="utf-8")
        redacted, _ = redact_text(text)
        if redacted != text:
            raise ValueError(f"residual secret-like content in artifact: {rel}")
        if rel not in {SUMMARY_NAME, MANIFEST_NAME}:
            if all(f'"{field}"' in text for field in RAW_STATE_FIELDS):
                raise ValueError(f"raw gateway state JSON present in artifact: {rel}")
    return {"files": len(files)}


def parse_owner(value: str | None) -> tuple[int, int] | None:
    if value is None:
        return None
    parts = value.split(":")
    if len(parts) != 2 or not all(part.isdigit() for part in parts):
        raise ValueError("--owner must be numeric UID:GID")
    return int(parts[0]), int(parts[1])


def apply_permissions(root: Path, owner: tuple[int, int] | None) -> None:
    if owner is not None and os.geteuid() != 0 and owner[0] != os.geteuid():
        raise PermissionError("refusing to chown artifact to another user as non-root")
    for dirpath, dirnames, filenames in os.walk(root, followlinks=False):
        base = Path(dirpath)
        os.chmod(base, 0o755)
        for name in dirnames:
            path = base / name
            if path.is_symlink():
                raise ValueError(f"symlink directory present: {path.relative_to(root)}")
            os.chmod(path, 0o755)
        for name in filenames:
            path = base / name
            if path.is_symlink() or not path.is_file():
                raise ValueError(f"non-regular artifact entry present: {path.relative_to(root)}")
            os.chmod(path, 0o644)
    if owner is not None:
        for dirpath, dirnames, filenames in os.walk(root, followlinks=False):
            base = Path(dirpath)
            os.chown(base, owner[0], owner[1])
            for name in dirnames:
                os.chown(base / name, owner[0], owner[1])
            for name in filenames:
                os.chown(base / name, owner[0], owner[1])


def export_artifact(
    source: Path, destination: Path, owner: tuple[int, int] | None = None
) -> dict[str, int]:
    """Create a sanitized, verified, unprivileged-readable artifact directory."""
    if destination.exists() or destination.is_symlink():
        raise ValueError(f"destination already exists: {destination}")
    created = False
    try:
        os.mkdir(destination, 0o700)
        created = True
        source_present = source.exists()
        source_files = _iter_source_files(source)
        exported: list[str] = []
        run_text = ""
        total_redactions = 0
        for rel in source_files:
            source_file = _safe_source_file(source, rel)
            if source_file is None:
                continue
            text = source_file.read_text(encoding="utf-8", errors="replace")
            redacted, count = redact_text(text)
            total_redactions += count
            target = destination / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(redacted, encoding="utf-8")
            exported.append(rel)
            if rel == "run.log":
                run_text = redacted
        _write_summary(
            destination,
            source_present,
            exported,
            run_text,
            total_redactions,
        )
        _write_manifest(destination, [*exported, SUMMARY_NAME])
        verify_artifact(destination)
        apply_permissions(destination, owner)
        return {"files": len(exported), "redactions": total_redactions}
    except Exception:
        if created:
            shutil.rmtree(destination, ignore_errors=True)
        raise


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path)
    parser.add_argument("--destination", type=Path)
    parser.add_argument("--owner", help="numeric UID:GID for the output tree")
    parser.add_argument(
        "--verify",
        type=Path,
        help="verify an existing sanitized artifact without modifying it",
    )
    args = parser.parse_args(argv)

    try:
        if args.verify is not None:
            if args.source is not None or args.destination is not None:
                parser.error("--verify cannot be combined with --source/--destination")
            stats = verify_artifact(args.verify)
            print(f"ARTIFACT_VERIFY: PASS files={stats['files']}")
            return 0
        if args.source is None or args.destination is None:
            parser.error("--source and --destination are required unless --verify is used")
        stats = export_artifact(
            args.source, args.destination, parse_owner(args.owner)
        )
        print(
            "ARTIFACT_RESULT: PASS "
            f"files={stats['files']} redaction_matches={stats['redactions']}"
        )
        return 0
    except Exception as error:
        label = "ARTIFACT_VERIFY" if args.verify is not None else "ARTIFACT_RESULT"
        print(f"{label}: FAIL: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
