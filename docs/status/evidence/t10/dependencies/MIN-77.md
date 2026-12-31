# MIN-77 / T06 final evidence slot

- **State:** OPEN — awaiting final physical evidence
- **Affects:** `mac-arm64-gateway-root-ci` (PASS，不再阻塞),
  `mac-arm64-gateway-physical` (BLOCKED), `xiaomi9-gateway` (BLOCKED),
  `xiaomi9-t15` (BLOCKED)
- **Current status:** root CI 修复后已全绿：PR #75 (701c4f5) 修复 PF 启停/
  健康证明与 handoff data-dir 绑定；PR #80 (850eba2) 修复 pfctl -E stderr
  token 解析与心跳清理；PR #90 (c4e99c9，head dbee407) 修复已释放 PF
  token 重复 -X 导致外部 owner 丢失，root run 52966066778 SUCCESS
  （PASS=241 FAIL=0、TEST COMPLETE PASS=22 FAIL=0、Section E 全 PASS、
  artifact `gateway-root-validation-52966066778-1`）；PR #91 (fec6fb9，
  已合并 main@9a8ada3) 后 root run 52968324435 SUCCESS（PASS=241 FAIL=0、
  TEST COMPLETE PASS=22 FAIL=0、peer matrix 46/46、Section E 全 PASS、
  artifact `gateway-root-validation-52968324435-1`；代码/workflow 与 main
  9a8ada3 等价）。main@9a8ada3 root run 52969406498 收口时 pending/queued，
  完成前不宣称 main 9a8ada3 root PASS。历史 main@236fb43 run 52964317326
  FAILED（PASS=239 FAIL=2，Section E external PF reference ownership）
  已由 PR #90 修复并保留为历史；e6abdf2 run 52929764216 FAIL 保留为历史。
  当前剩余阻塞是修复后 CI 工件上的物理 Mac root/admin 与 Xiaomi 9 真机
  透明数据面/来源身份/停止恢复与 DHCP 恢复证据；T15 按 ADR-0022
  （Accepted）的 M1 生效范围仍产品未完成（PR #91 逐类聚合计数切片已合并，
  不等于 T15 Done）。

## Required final evidence

- [x] Root-cause fixes and fixed-code root CI green: PR #90 run 52966066778
      SUCCESS and PR #91 run 52968324435 SUCCESS (PASS=241 FAIL=0, TEST
      COMPLETE PASS=22 FAIL=0, peer 46/46, Section E all PASS; equivalent to
      main 9a8ada3). main 9a8ada3 run 52969406498 still pending at closeout.
- [ ] Xiaomi 9 standard Wi-Fi static-IP configuration on a fixed CI artifact:
      Desktop/Lite IPv4 TCP 80/443 HTTP/HTTPS/WSS evidence with
      `source_type=gateway`, default `unknown` and `--devices` `inferred`
      identity layers as applicable, stop/restart/recovery and DHCP
      restoration (handoff: docs/status/2026-12-31-min77-t14-handoff.md).
- [ ] Physical Mac root/admin Gateway data-plane revalidation (not CI VM).
- [ ] Under M1 (ADR-0022 Accepted, owner 2026-12-31 active scope): remaining
      T15 WP3–WP7 collection/routing-outcome/DNS/QUIC/IPv6/conditional-
      plaintext and real-device evidence; T14 cleanup recorded.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
