# MIN-78 / T07 脱敏证据节选

来源：`main` 基线 `9408678`（含 PR #75 `701c4f5`）、分支 `test/min78-t07-final-matrix` head `c89d6a8` 的 GitHub-hosted ephemeral macOS arm64 VM root CI run `52935206854`（https://github.com/mbpz/proxybot/actions/runs/52935206854），artifact `gateway-root-validation-52935206854-1` id `18316659579`，digest `sha256:cab416f3f755b5498d5a71dd29bdabcf1bf8ec430c65098d7e06c585d263bc2a`（82 文件，本地 `--verify` 通过）。

- `validation-summary.txt`：CAPABILITY PASS、`PASS=204 FAIL=0`、`VALIDATION_RESULT: PASS`、cleanup failed=0、无 raw state。
- `pf-enable-probe.log`：真实 macOS `pfctl -E` exit 0，stdout 为空，`Token : [REDACTED]` 在 stderr；证明必须合并 stdout/stderr 捕获。
- `pf-info-enabled-probe.log`：`pfctl -s info` exit 0 且 `Status: Enabled`。
- `recovery-handoff-identity.log`：无 token 基线为 local_proxy/unknown，伪造 token 被拒，有效 token 记录 gateway/tun_source_ip/inferred。
- `wireguard-peer-matrix.log/json`：46/46 PASS，一次性 device secret 不入 state/日志/报告；`secret_values_recorded=false`、`device_private_keys_in_evidence=false`。
- `crates-test-summary.txt`：工作区 crate 测试摘要（280 passed / 0 failed / 7 ignored）。
- `sanitized-manifest.sha256`：原 CI 工件 80 个导出文件 + summary/manifest 的 SHA-256 清单。

`MANIFEST.sha256` 校验本目录节选文件（不含自身）。本目录不含 raw `state.json`、`singbox.json`、handoff key 或任何一次性 secret。
