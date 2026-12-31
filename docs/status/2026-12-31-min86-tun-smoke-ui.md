# MIN-86 WP2c — 真实 utun pcap smoke 与聚合 flow UI 投影

日期：2026-12-31。基线：`main@2091bb0`（PR #81 WP2b 已合入）。范围：
在 GitHub-hosted macOS arm64 root runner 上验证真实 `PcapTunSource`，并将
`state.json`/CLI 中已有的聚合 `flow_evidence` 投影到 typed Gateway UI 状态；
不修改 Linear、不自行合并、不本地 release build/package、不操作实体
Xiaomi 9 或本机 root。

## 结论

1. **真实 utun BPF/pcap 抓包可用**。`proxybot tun-pcap-smoke` 在 GitHub
   runner 上创建真实 `utun4`，生产 `PcapTunSource` 打开的链路类型为
   **`DLT_NULL`**（不是 Ethernet）；受限 `snaplen=256`、`buffer_size=256 KiB`、
   `timeout=100ms`、`filter=ip or ip6` 配置有效。注入大于 snaplen 的 IPv4/UDP
   包后，聚合观测到 `l3_packets=2 l3_bytes=2800 l4_flows=2 l4_packets=2
   l4_bytes=2800`，且聚合快照 `records=0`、不含 payload 标记/端点字段；
   idle stop 67ms、Drop 0ms、不可用接口 17ms 均未阻塞，失败明确报告
   `unavailable` + error。
2. **真实 root 验证发现并修复一个关闭顺序问题**：原实现在正常 stop 时先
   终止 sing-box，导致 utun 先消失，观测 worker 读到 “The interface
   disappeared” 并把正常关闭记成 `unavailable` + `flow_capture_error`。
   现在 supervisor 在终止 child / 拆除网络前先向观测源发 `request_stop()`；
   已请求关闭时的接口消失按干净的 `stale` 处理，真实运行中未请求的读取失败
   仍按 `unavailable` + error 诚实报告。
3. **typed UI 投影完成**：新增 aggregate-only `FlowEvidenceSummary` 与
   `GatewayFlowEvidenceView`（freshness、L3/L4 counters、updated_at_ms、
   capture_error、固定 `scope=l3_l4_metadata_only`、`application_plaintext=false`），
   接入 `GatewaySnapshot`/`GatewayUiStatus`、Lite Web renderer、Desktop
   headless model/renderer 与 CLI；不会暴露逐流记录、端点、端口或 payload。
   明确区分“L3/L4 observed metadata”与“application plaintext”。

## 真实 root 证据（GitHub-hosted macOS arm64 VM）

- OS probe（artifact）：macOS 26.7.3 / `RELEASE_ARM64_VMAPPLE arm64`，
  runner uid 501，passwordless sudo 可用。
- 真实 smoke 运行：workflow run `52944455234`（commit `3b1b292`），
  脱敏工件 `gateway-root-validation-52944455234-1`，文件
  `tun-pcap-smoke.log`：

```text
TUN_PCAP_SMOKE: created interface=utun4 local=198.18.0.1 peer=198.18.0.2
TUN_PCAP_SMOKE: capture_open interface=utun4 linktype=DLT_NULL snaplen=256 buffer_bytes=262144 timeout_ms=100 filter=ip or ip6
TUN_PCAP_SMOKE: inject direct_write=ok
TUN_PCAP_SMOKE: inject udp_socket=ok
TUN_PCAP_SMOKE: aggregate freshness=live l3_packets=2 l3_bytes=2800 l4_flows=2 l4_packets=2 l4_bytes=2800 records=0
TUN_PCAP_SMOKE: idle_stop ms=67 freshness=stale records=0
TUN_PCAP_SMOKE: drop_cleanup ms=0
TUN_PCAP_SMOKE: unavailable_cleanup ms=17 freshness=unavailable error_present=true l3_packets=None
TUN_PCAP_SMOKE: PASS linktype=DLT_NULL packet_observed=true idle_stop_ms=67 drop_ms=0 unavailable_ms=17
TUN_PCAP_SMOKE_RESULT: PASS
```

- 同次 root Gateway 生命周期验证为 `PASS=210 FAIL=5`；5 个失败全部是真实
  发现的正常关闭/PF 拆除时 utun 先消失导致 `freshness=unavailable` +
  `capture_error='pcap read failed on TUN: libpcap error: The interface
  disappeared'`，不是抓包打开/统计失败（running 阶段 `flow_evidence`
  均为 `live` 且 `l3_packets=None`，符合无流量时不伪造 0）。修复后的最终
  root 运行结果见下方“最终 root run”。
- 真实 `gateway status`/state 断言覆盖 running `live`、正常 stop 与 PF
  heartbeat 拆除后 `stale`、聚合-only（records 必须为空、flow_evidence
  不得出现 endpoints/counters 之外字段、`flow_capture_error` 为空）。
- 修复提交 `ab6a5ea` 同时让 `requested_stop_turns_interface_disappearance_into_clean_stale`
  测试完全确定（同步等待 worker 进入 `next_event` 后再置 stop 标志，不再
  与 channel send 竞态）。

### 最终 root run

- 最终修复后的 root workflow run：**`52946623407`**（commit `ab6a5ea`），
  GitHub-hosted macOS arm64 runner，结论 **success**；脱敏工件
  `gateway-root-validation-52946623407-1`（81 个 allowlist 文件，manifest
  校验通过，raw gateway state 不包含）。
- `tun-pcap-smoke.log` 完整出现：`TUN_PCAP_SMOKE_RESULT: PASS`，
  `linktype=DLT_NULL`、`l3_packets=2 l3_bytes=2800 l4_flows=2 l4_packets=2
  l4_bytes=2800 records=0`、`idle_stop_ms=73`、`drop_ms=0`、
  `unavailable_ms=0`（freshness=unavailable、error_present=true、
  l3_packets=None）。
- `run.log`：**`PASS=215 FAIL=0`**，`VALIDATION_RESULT: PASS`；所有
  running 阶段 state 为 `flow_evidence freshness=live`（无流量时 counters
  为 `None`，不伪造 0），normal stop / PF heartbeat recovery / repeated stop
  后为 `freshness=stale`、`records=0`、`capture_error=None`；supervisor
  `kill -9` 后 stale stop 仍恢复 clean stopped。`cleanup.log` 无未恢复网络。
- 同次 workflow 的 `crates-test.log`（workspace crate tests，含本次
  `gateway::tun_capture`、`gateway::run`、`gateway::ui`、`proxybot-core`
  contract）通过；`validation-summary.txt` 记录 `recorded_fail_lines: 0`。
- 最终 head `96425fd`（含 stale status 降级修复与文档）再次运行 root
  workflow：run **`52948001029`** 同样 **success**，工件
  `gateway-root-validation-52948001029-1`；`tun-pcap-smoke.log` 仍为
  `DLT_NULL`、`l3_packets=2 l3_bytes=2800 l4_flows=2`、`records=0`、
  `TUN_PCAP_SMOKE_RESULT: PASS`，`run.log` 仍为 `PASS=215 FAIL=0`。

## UI 投影与数据边界

- `crates/proxybot-core/src/flow.rs`：`FlowEvidenceSummary` 只有
  `counters/freshness/updated_at_ms`，没有记录字段；`from_snapshot` 丢弃
  records；`mark_stale_if_live` 用于 owner 不存活时的 freshness 降级。
- `crates/proxybot-core/src/gateway.rs`：`GatewaySnapshot.flow_evidence`、
  `flow_capture_error` 与 `GatewayUiStatus.flow_evidence`
  (`GatewayFlowEvidenceView`)；`scope` 固定标明 `l3_l4_metadata_only`，
  `application_plaintext=false`；legacy JSON 缺字段默认 `freshness=unknown`
  与 counters `None`，绝不伪造 0；`normalize_snapshot_freshness` 与
  `GatewayUiStatus::from_snapshot` 对非存活 runtime 把 live 降级为 stale。
- `crates/proxybot-engine/src/gateway/run.rs`：SingBox supervisor 把
  `state.flow_evidence`/`flow_capture_error` 投影进 typed snapshot 与 CLI
  status；`status` 只输出 aggregate summary、scope 与错误。
- `crates/proxybot-engine/src/gateway/ui.rs`、`transport.rs`：WireGuard
  daemon/runtime 的 aggregate flow evidence 进入同一 typed snapshot；
  records 仍仅保留有界内存，不进入 UI/磁盘。
- Lite Web：`minimal/web/gateway-ui.js` 增加 `flowEvidenceView` /
  `flowCounterRows` / `flowScopeText`，`index.html` 增加 “L3/L4 flow
  observation” 区块；明确显示 unknown/unavailable/stale 与 capture error，
  并标注 “L3/L4 metadata only — observed packet/flow metadata, not
  application plaintext, payload, or forwarding/decryption proof”。
- Desktop：`d5_models.rs` 增加 `GatewayFlowEvidenceModel` 与 headless
  `render_lines` 的 `flow:` 行；`components.rs` Gateway 卡片显示同字段与
  plaintext/scope 说明。
- 隐私：UI/status/CLI/state 均不含逐流端点、端口、device id、payload；
  有界 1024 内存表、`FlowOutcome::Unknown`、IPv6/inet6 缺口与用户裁决 A
  的说明保持不变。L3/L4 observed 不等于 application plaintext，也不证明
  forwarded/relayed/decrypted。

## 本地验证

- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-core --test contract`：**19 passed**（含 aggregate-only、无 plaintext 声明、dead freshness 降级、legacy default）。
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::flow_collector`：**16 passed**。
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::tun_capture`：**9 passed**（含 requested-stop 接口消失干净 stale 负例，连续重复 5 次通过）。
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::run -- --skip start_rejects_a_lease_held_by_the_other_backend`：**43 passed**（含 stop 恢复 live→stale 降级与 snapshot/CLI 聚合投影）。
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::ui`：**8 passed**。
- `cargo test --locked --manifest-path minimal/Cargo.toml`：**46 unit + 8 `min39_profile` + 3 `min92_shared_profile` passed**。
- `cargo test --locked --manifest-path desktop/Cargo.toml`：**85 unit + 8 `d5_model_harness` passed**。
- `node minimal/web/ui-regression.test.cjs`：**14 passed**；`node minimal/web/tls-hints.test.cjs`：**5 passed**。
- `python3 .github/scripts/gateway_root_validation_artifact_test.py`：**9 passed**。
- `cargo clippy --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib --no-deps -- -D warnings`：通过；`cargo clippy --locked --manifest-path minimal/Cargo.toml --bin proxybot --no-deps -- -D warnings`：通过。
- `cargo fmt` 对改动文件/workspace 检查：通过。`proxybot-core --lib` clippy 仍停在既有 `QueryResponse::GatewayStatus(GatewayUiStatus)` 的 `large_enum_variant` 警告（未做无关 enum boxing）。
- 未运行：本地 release build/package、实体 Xiaomi 9/ADB、本机 root；真实 root 仅通过 GitHub-hosted workflow 工件。

## 尚未完成 / 下一步

- 最终 root run 所有 Gateway 生命周期阶段通过（见上方回填）。
- IPv6/inet6 数据面与 IPv6 上下文/方向仍未实现。
- 路由结果（sing-box 最终 forwarded/relayed/dropped/reject）仍未接入，`outcome` 保持 unknown。
- SQLite 持久化/查询与逐流 UI 政策仍未决定；本切片只投影聚合摘要。
- Xiaomi 9 逐类真实流量与停止/恢复矩阵仍未执行；用户裁决 A/M1 不变，不把本切片称为全流量验收或明文抓取。
