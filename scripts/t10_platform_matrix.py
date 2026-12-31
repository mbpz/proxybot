#!/usr/bin/env python3
"""FULLTEST-T10 / MIN-81 platform coverage matrix ledger renderer and checker.

The JSON ledger (docs/status/evidence/t10/platform-coverage-matrix.json) is the
single source of truth.  The markdown document under docs/status is generated
from it.  Pure standard library; no network access, no build, no device access.

Commands:
  render [--write]   render the markdown document (to stdout or to DOC)
  check              validate the ledger and fail if the checked-in document is stale
  self-test          run in-memory rule tests
"""

from __future__ import annotations

import argparse
import copy
import json
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LEDGER = ROOT / "docs/status/evidence/t10/platform-coverage-matrix.json"
DOC = ROOT / "docs/status/2026-12-31-t10-platform-browser-coverage-matrix.md"
ALLOWED_STATUSES = (
    "PASS",
    "FAIL",
    "BLOCKED",
    "NOT_APPLICABLE",
    "CANCELED",
    "UNEXECUTED",
)
STATUS_LABELS = {
    "PASS": "已执行且有证据（仅限该行工件/环境/范围）",
    "FAIL": "已执行但失败；保留失败证据，修复后须复跑",
    "BLOCKED": "外部前置/产品缺口/环境阻塞，未通过",
    "NOT_APPLICABLE": "不在产品支持/承诺范围内（不是通过）",
    "CANCELED": "用户因硬件不可用取消（不是通过，不再待办）",
    "UNEXECUTED": "未执行（无设备/无负载窗口/无测试入口等）",
}
ID_RE = re.compile(r"^[a-z0-9][a-z0-9-]*$")


def load(path: Path = LEDGER) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def _evidence_ok(item: str) -> bool:
    if not isinstance(item, str) or not item.strip():
        return False
    if item.startswith("https://"):
        return True
    if item.startswith("docs/"):
        return (ROOT / item).is_file()
    return False


def _dep_map(ledger: dict) -> dict:
    return {d["issue"]: d for d in ledger.get("dependencies", [])}


def validate(ledger: dict) -> list[str]:
    errors: list[str] = []
    if ledger.get("schemaVersion") != 1:
        errors.append("schemaVersion must be 1")

    deps = _dep_map(ledger)
    for issue, dep in deps.items():
        if dep.get("state") not in ("open", "final"):
            errors.append(f"{issue}: dependency state must be open|final")
        if not isinstance(dep.get("requiredFinalEvidence"), str) or not dep[
            "requiredFinalEvidence"
        ].strip():
            errors.append(f"{issue}: requiredFinalEvidence must be non-empty")
        if dep.get("state") == "final":
            if not dep.get("finalCommit"):
                errors.append(f"{issue}: final dependency requires finalCommit")
            evidence = dep.get("finalEvidence") or []
            if not evidence:
                errors.append(f"{issue}: final dependency requires finalEvidence")
            for item in evidence:
                if not _evidence_ok(item):
                    errors.append(f"{issue}: missing/invalid finalEvidence {item!r}")
        else:
            if dep.get("finalEvidence"):
                errors.append(f"{issue}: open dependency must not carry finalEvidence")

    rows: dict[str, dict] = {}
    for section in ledger.get("sections", []):
        if not section.get("id") or not section.get("title"):
            errors.append("section requires id and title")
        if not section.get("rows"):
            errors.append(f"section {section.get('id')}: no rows")
        for row in section.get("rows", []):
            rid = row.get("id")
            if not rid or not ID_RE.match(rid):
                errors.append(f"bad row id {rid!r}")
                continue
            if rid in rows:
                errors.append(f"duplicate row id {rid}")
            rows[rid] = row
            for field in ("surface", "status", "artifact", "environment", "issue", "limitations"):
                if not isinstance(row.get(field), str) or not row[field].strip():
                    errors.append(f"{rid}: {field} must be non-empty")
            status = row.get("status")
            if status not in ALLOWED_STATUSES:
                errors.append(f"{rid}: invalid status {status!r}")
            evidence = row.get("evidence")
            if not isinstance(evidence, list) or not evidence:
                errors.append(f"{rid}: evidence must be a non-empty list")
            else:
                for item in evidence:
                    if not _evidence_ok(item):
                        errors.append(f"{rid}: missing/invalid evidence {item!r}")
            blocking = row.get("blockingIssues") or []
            related = row.get("relatedIssues") or []
            for issue in list(blocking) + list(related):
                if issue not in deps:
                    errors.append(f"{rid}: unknown dependency {issue}")
            if status == "PASS" and blocking:
                errors.append(f"{rid}: PASS row cannot have blockingIssues {blocking}")
            if status != "PASS" and not row.get("limitations", "").strip():
                errors.append(f"{rid}: non-PASS row requires limitations/reason")

    for issue, dep in deps.items():
        affected = dep.get("affects") or []
        if not affected:
            errors.append(f"{issue}: affects must list at least one row")
        for rid in affected:
            if rid not in rows:
                errors.append(f"{issue}: affects unknown row {rid}")
                continue
            row = rows[rid]
            blocking = row.get("blockingIssues") or []
            related = row.get("relatedIssues") or []
            if issue not in blocking and issue not in related:
                errors.append(f"{issue}: affected row {rid} does not reference issue")
            if dep.get("state") == "final" and issue in blocking:
                errors.append(
                    f"{issue}: marked final but row {rid} still lists it in blockingIssues"
                )
        for rid, row in rows.items():
            if issue in (row.get("blockingIssues") or []) and rid not in affected:
                errors.append(f"{issue}: row {rid} blocked by issue but not in affects")

    if not ledger.get("sync", {}).get("steps"):
        errors.append("sync.steps must be non-empty")
    if not ledger.get("nonClaims"):
        errors.append("nonClaims must be non-empty")
    return errors


def status_counts(ledger: dict) -> dict:
    counts = {s: 0 for s in ALLOWED_STATUSES}
    total = 0
    for section in ledger.get("sections", []):
        for row in section.get("rows", []):
            counts[row["status"]] = counts.get(row["status"], 0) + 1
            total += 1
    counts["TOTAL"] = total
    return counts


def fmt_cell(text: str) -> str:
    return str(text).replace("|", "\\|").replace("\n", "<br>")


def evidence_link(item: str) -> str:
    if item.startswith("https://"):
        label = item
        m = re.search(r"github\.com/[^/]+/[^/]+/actions/runs/(\d+)", item)
        if m:
            label = f"CI run {m.group(1)}"
        m = re.search(r"github\.com/[^/]+/[^/]+/pull/(\d+)", item)
        if m:
            label = f"PR #{m.group(1)}"
        m = re.search(r"github\.com/[^/]+/[^/]+/releases/tag/([^/]+)$", item)
        if m:
            label = f"Release {m.group(1)}"
        m = re.search(r"linear\.app/[^/]+/issue/([A-Z]+-\d+)", item)
        if m:
            label = f"Linear {m.group(1)}"
        return f"[{label}]({item})"
    target = os.path.relpath(ROOT / item, DOC.parent)
    label = item[5:] if item.startswith("docs/") else item
    return f"[{label}]({target})"


def render(ledger: dict) -> str:
    lines: list[str] = []
    lines.append(f"# {ledger['title']}")
    lines.append("")
    lines.append(
        "> 本文件由 `scripts/t10_platform_matrix.py render` 从 "
        "`docs/status/evidence/t10/platform-coverage-matrix.json` 生成；"
        "请修改账本后重跑 `render --write` 与 `check`，不要手工改表。"
    )
    lines.append("")
    lines.append(f"- **Issue：** [{ledger['issue']}]({ledger['issueUrl']})")
    lines.append(f"- **审计日期：** {ledger['auditDate']}")
    base = ledger["baseline"]
    lines.append(
        f"- **审计基线：** `origin/main@{base['auditMain'][:7]}`"
        f"（`{base['auditMain']}`）；抓取于 {base['fetchedAt']}"
    )
    lines.append(
        f"- **T01 最终验收基线：** `main@{base['t01AcceptanceMain'][:7]}`"
        f"（`{base['t01AcceptanceMain']}`，MIN-72 Done 记录）"
    )
    lines.append(f"- **最终候选（FINAL_COMMIT/tag）：** {base['finalCandidate']}")
    lines.append("- **当前建议 MIN-81 状态：** Backlog（保留；本矩阵为账本，"
                 "非 PASS 签收；待依赖项补最终证据并按本文件回填）")
    lines.append("")

    lines.append("## 最终 commit / 工件口径")
    lines.append("")
    lines.append(ledger["finalCommitPolicy"])
    lines.append("")

    lines.append("## 状态图例")
    lines.append("")
    lines.append("| 状态 | 含义 |")
    lines.append("| --- | --- |")
    for status in ALLOWED_STATUSES:
        lines.append(f"| `{status}` | {STATUS_LABELS[status]} |")
    lines.append("")

    counts = status_counts(ledger)
    lines.append("## 状态分布")
    lines.append("")
    lines.append("| 总格数 | " + " | ".join(f"`{s}`" for s in ALLOWED_STATUSES) + " |")
    lines.append("| ---: | " + " | ".join("---:" for _ in ALLOWED_STATUSES) + " |")
    lines.append(
        f"| {counts['TOTAL']} | "
        + " | ".join(str(counts[s]) for s in ALLOWED_STATUSES)
        + " |"
    )
    lines.append("")
    lines.append(
        "> 状态分布由账本计算；PASS 仅覆盖该行写明的工件/环境/产品面，"
        "不代表其他平台或最终候选。"
    )
    lines.append("")

    lines.append("## 阅读方式与证据分层")
    lines.append("")
    for note in ledger.get("readingNotes", []):
        lines.append(f"- {note}")
    lines.append("")

    for section in ledger["sections"]:
        lines.append(f"## {section['title']}")
        lines.append("")
        if section.get("intro"):
            lines.append(section["intro"])
            lines.append("")
        lines.append(
            "| ID | 产品面 / 客户端 | 状态 | 最终 commit / 工件 | OS / 版本 / 架构 · 物理 vs CI/VM/headless | 对应 issue | 证据（仓库路径 / URL） | 限制 / 依赖 |"
        )
        lines.append("| --- | --- | --- | --- | --- | --- | --- | --- |")
        for row in section["rows"]:
            evidence = "；".join(evidence_link(x) for x in row["evidence"])
            lines.append(
                "| `{}` | {} | **{}** | {} | {} | {} | {} | {} |".format(
                    row["id"],
                    fmt_cell(row["surface"]),
                    row["status"],
                    fmt_cell(row["artifact"]),
                    fmt_cell(row["environment"]),
                    fmt_cell(row["issue"]),
                    fmt_cell(evidence),
                    fmt_cell(row["limitations"]),
                )
            )
        lines.append("")

    lines.append("## 仍依赖 MIN-77 / 78 / 82 / 84 / 85 / 86 的格与自动同步")
    lines.append("")
    lines.append(
        "以下依赖来自账本 `dependencies`；每项列出受影响行、当前状态、"
        "待回填的最小证据与证据槽。依赖标记为 `open` 时，"
        "校验脚本禁止任何受影响行标为 PASS。"
    )
    lines.append("")
    rows_by_id: dict[str, dict] = {}
    for section in ledger["sections"]:
        for row in section["rows"]:
            rows_by_id[row["id"]] = row
    for dep in ledger["dependencies"]:
        lines.append(f"### {dep['issue']} / {dep['title']}")
        lines.append("")
        state = dep["state"]
        lines.append(f"- **当前状态：** `{state}`（{'未完成，等待最终证据' if state == 'open' else '最终证据已回填'}）")
        if dep.get("linear"):
            lines.append(f"- **Issue：** [{dep['issue']}]({dep['linear']})")
        affected = dep.get("affects", [])
        lines.append(
            "- **受影响格：** "
            + "，".join(
                f"`{rid}`（当前 **{rows_by_id[rid]['status']}**）" for rid in affected
            )
        )
        lines.append(f"- **需回填的最小最终证据：** {dep['requiredFinalEvidence']}")
        lines.append(f"- **证据槽：** `{dep.get('evidenceSlot', '')}`")
        if dep.get("suggestion"):
            lines.append(f"- **建议：** {dep['suggestion']}")
        if dep.get("finalEvidence"):
            lines.append(
                "- **最终证据：** "
                + "；".join(evidence_link(x) for x in dep["finalEvidence"])
                + (f"（commit `{dep['finalCommit']}`）" if dep.get("finalCommit") else "")
            )
        else:
            lines.append("- **最终证据：** 未提供")
        lines.append("")

    lines.append("## 自动同步与签收操作")
    lines.append("")
    lines.append(ledger["sync"]["mechanism"])
    lines.append("")
    lines.append("```bash")
    for cmd in ledger["sync"]["commands"]:
        lines.append(cmd)
    lines.append("```")
    lines.append("")
    for i, step in enumerate(ledger["sync"]["steps"], 1):
        lines.append(f"{i}. {step}")
    lines.append("")
    if ledger["sync"].get("ci"):
        lines.append(f"**CI 自动校验：** {ledger['sync']['ci']}")
        lines.append("")

    lines.append("## 非声明 / 未覆盖边界")
    lines.append("")
    for item in ledger["nonClaims"]:
        lines.append(f"- {item}")
    lines.append("")
    lines.append("---")
    lines.append("")
    lines.append(
        "[![](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)]"
        "(https://github.com/deepseek-ai/deepseek-harness)"
    )
    lines.append("")
    return "\n".join(lines)


def self_test() -> None:
    ledger = load()
    base_errors = validate(ledger)
    assert not base_errors, base_errors

    # PASS + blocking issue must fail
    bad = copy.deepcopy(ledger)
    for sec in bad["sections"]:
        for row in sec["rows"]:
            if row["id"] == "xiaomi9-gateway":
                row["status"] = "PASS"
    errs = validate(bad)
    assert any("PASS row cannot have blockingIssues" in e for e in errs), errs

    # invalid status must fail
    bad = copy.deepcopy(ledger)
    bad["sections"][0]["rows"][0]["status"] = "DONE"
    errs = validate(bad)
    assert any("invalid status" in e for e in errs), errs

    # missing evidence path must fail
    bad = copy.deepcopy(ledger)
    bad["sections"][0]["rows"][0]["evidence"] = ["docs/status/does-not-exist.md"]
    errs = validate(bad)
    assert any("missing/invalid evidence" in e for e in errs), errs

    # final dependency without final evidence must fail
    bad = copy.deepcopy(ledger)
    bad["dependencies"][0]["state"] = "final"
    bad["dependencies"][0]["finalCommit"] = "abc"
    errs = validate(bad)
    assert any("final dependency requires finalEvidence" in e for e in errs), errs

    # final dependency still listed as blocker must fail
    bad = copy.deepcopy(ledger)
    dep = bad["dependencies"][0]
    dep["state"] = "final"
    dep["finalCommit"] = "abc"
    dep["finalEvidence"] = ["https://example.invalid/evidence"]
    errs = validate(bad)
    assert any("marked final but row" in e for e in errs), errs

    # rendering is deterministic and includes every row id
    text = render(ledger)
    assert text == render(ledger)
    for sec in ledger["sections"]:
        for row in sec["rows"]:
            assert f"`{row['id']}`" in text, row["id"]
    assert f"| {status_counts(ledger)['TOTAL']} |" in text

    print("t10_platform_matrix self-test: OK")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)
    p_render = sub.add_parser("render", help="render markdown from the ledger")
    p_render.add_argument("--write", action="store_true", help="write DOC file")
    sub.add_parser("check", help="validate ledger and generated document")
    sub.add_parser("self-test", help="run in-memory rule tests")
    args = parser.parse_args(argv)

    if args.cmd == "self-test":
        self_test()
        return 0

    ledger = load()
    errors = validate(ledger)
    if args.cmd == "render":
        text = render(ledger)
        if args.write:
            DOC.write_text(text, encoding="utf-8")
            print(f"wrote {DOC.relative_to(ROOT)} ({len(text.splitlines())} lines)")
        else:
            sys.stdout.write(text)
        if errors:
            for e in errors:
                print(f"LEDGER ERROR: {e}", file=sys.stderr)
            return 1
        return 0

    if args.cmd == "check":
        if errors:
            for e in errors:
                print(f"LEDGER ERROR: {e}", file=sys.stderr)
        else:
            expected = render(ledger)
            if not DOC.is_file():
                print(f"GENERATED DOC MISSING: {DOC.relative_to(ROOT)}", file=sys.stderr)
                errors.append("missing generated doc")
            elif DOC.read_text(encoding="utf-8") != expected:
                print(
                    "GENERATED DOC STALE: run `python3 scripts/t10_platform_matrix.py render --write`",
                    file=sys.stderr,
                )
                errors.append("stale generated doc")
        if errors:
            print(f"t10_platform_matrix check: FAILED ({len(errors)} error(s))", file=sys.stderr)
            return 1
        counts = status_counts(ledger)
        print(
            "t10_platform_matrix check: OK "
            f"cells={counts['TOTAL']} "
            + " ".join(f"{s}={counts[s]}" for s in ALLOWED_STATUSES)
        )
        return 0
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
