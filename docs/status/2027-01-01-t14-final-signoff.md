# MIN-85 / T14 最终恢复门禁签收（2027-01-01）

结论：**MIN-85 / T14 已完成并由监督签收，父项 MIN-71 同时收口 Done。** 当前 Linear
Mini team 没有 triage、backlog、unstarted 或 started 状态的 issue。

## 最终 root 门禁

- 代码基线：`main@0411e8a`（PR #114；T14 共享存储补洞已合并，20 项单测与 2 项 GitHub
  CI 通过）。
- 运行时间：2027-01-01T14:29:35.507563+08:00；有效 UID 0；命令退出码 **0**。
- 结果：`T14_FINAL_GATE: PASS`、`eligible_for_manual_signoff=True`、`BLOCKERS=0`。
  门禁脚本按设计不修改 Linear；监督在机主确认与完整 root PASS 后完成状态签收。
- 12 项全部 PASS：`processes`、`listeners`、`profile_lease`、`forwarding`、`pf`、
  `launchd`、`formal_profile`、`temp_sensitive`、`host_network`、`phone_state`、
  `owner_attestation`、`dependencies`。
- 无 ProxyBot/sing-box/WireGuard/构建进程，无默认或测试端口监听，无 Gateway
  state/lease/PF anchor/规则/文件，无 ProxyBot launchd job；正式 profile 哈希与模式匹配
  基线；临时目录无敏感私钥、原始 SQLite、HAR/pcap、handoff 或 secret。
- 仅保留门禁明确列为非阻塞的非敏感临时日志/报告/savedState residue，不写入 PASS 为已删除。

## 手机与机主确认

- 设备：Xiaomi 9 `f1a524f0`，Android 11 / MIUI。
- 2027-01-01 最终只读实拍确认：Wi-Fi 已连接且 validated、IP 设置 DHCP、代理无、VPN 无；
  Chrome 直连 `https://example.com/?post_reboot_final=1` 正常；用户 CA 页最终为空；
  共享存储搜索 `proxybot` 无结果。
- 历史基线脱敏截图记录清理前 2 条 `ProxyBot Local CA`、0 条无关用户 CA；后续测试轮次曾
  安装/重装测试 CA，最终状态以本次标准 UI 实拍的空列表为准。
- 机主 `zeng doug` 于 2027-01-01T14:29:07+08:00 明确确认最终状态；仓库外 attestation
  记录 `owner_confirmed=true`、`evidence_sanitized=true`、`no_secrets_included=true`，参数为
  serial `f1a524f0`。未记录 PIN、生物识别输入、无关证书详情、cookie、真实流量或任何密钥。

## 共享存储补漏与证据

最终复核曾在共享存储根目录发现 4 个 `proxybot-*.xml` UI hierarchy 测试工件；它们是旧门禁只
检查 `/sdcard/Download` 时漏检的真实残留。已按精确路径删除且未导出内容；PR #114 随后让门禁
扫描 `/sdcard` 前三层的 `proxybot*` 与 `pb-*`，任何命中或扫描失败均 fail-closed。

仓库外证据目录 `/private/tmp/proxybot-t14-codex-20270101/` 包含 6 张脱敏截图、实际
attestation、最终 JSON/文本 gate 报告、退出码与 `MANIFEST.sha256`；MANIFEST 内每个文件均通过
`shasum -a 256 -c`。截图与 attestation 保留在仓库外，不提交原始手机工件或敏感材料。

| 脱敏证据 | SHA-256 |
| --- | --- |
| 历史用户 CA before | `54def61ff79a7b8a5cbc703d603829cb66ddea513637b751f79d589910d1ed8a` |
| 最终用户 CA after | `bcc7c077459166fd5b3e12814fafd2b29456a09acfba00941ad90ae0952dc62c` |
| Wi-Fi DHCP / 代理无 | `67497d8f33b4087efcd6c06d200544245e878a7abb9ee3fc8f85384f468382c0` |
| 共享存储搜索无结果 | `116a7ec327118ddfd68f59c7cc27991a4fb6e0a6e231774512c3930cd00ee2ff` |
| Chrome example.com 正常 | `038f7a044cada9b73173c3345e802b8405753b1792986cca965fb499cb3c00ed` |

最终状态：MIN-85 Done；MIN-71 Done。M1 的既有环境边界仍以
[MIN-86 收敛报告](2027-01-01-min86-t15-m1-convergence.md)为准，不因 T14 签收改写为已执行。
