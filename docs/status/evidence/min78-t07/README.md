# MIN-78 / T07 脱敏证据节选

最终 main 基线 `850eba2`（已合并 PR #80，含 PR #75 `701c4f5`、#81/#82/#76）的 GitHub-hosted ephemeral macOS arm64 VM root CI run `52936754088`（https://github.com/mbpz/proxybot/actions/runs/52936754088），artifact `gateway-root-validation-52936754088-1` id `18317204954`，digest `sha256:56132c2e54cbe85b477c49692a19b803ea2a6ffdedd20fc20d51d1fbf087abda`（82 文件，本地 `--verify` 通过）。

- `validation-summary.txt`：CAPABILITY PASS、`PASS=204 FAIL=0`、`VALIDATION_RESULT: PASS`、cleanup failed=0、无 raw state。
- `pf-enable-probe.log`：真实 macOS `pfctl -E` exit 0，stdout 为空，`Token : [REDACTED]` 在 stderr；证明必须合并 stdout/stderr 捕获。
- `pf-info-enabled-probe.log`：`pfctl -s info` exit 0 且 `Status: Enabled`。
- `recovery-handoff-identity.log`：无 token 基线为 local_proxy/unknown，伪造 token 被拒，有效 token 记录 gateway/tun_source_ip/inferred。
- `wireguard-peer-matrix.log/json`：46/46 PASS，一次性 device secret 不入 state/日志/报告；`secret_values_recorded=false`、`device_private_keys_in_evidence=false`。
- `crates-test-summary.txt`：工作区 crate 测试摘要（280 passed / 0 failed / 7 ignored）。
- `sanitized-manifest.sha256`：原 CI 工件 80 个导出文件 + summary/manifest 的 SHA-256 清单。

代码 head `c89d6a8` 的 root run `52935206854`（artifact `18316659579`，digest `sha256:cab416f3f755b5498d5a71dd29bdabcf1bf8ec430c65098d7e06c585d263bc2a`）作为修复分支合并前证据保留在报告中。`MANIFEST.sha256` 校验本目录节选文件（不含自身）。本目录不含 raw `state.json`、`singbox.json`、handoff key 或任何一次性 secret。
