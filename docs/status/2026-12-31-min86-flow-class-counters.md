# MIN-86 / T15 WP3–WP5 逐类 L3/L4 观测计数切片（2026-12-31）

结论：本轮在 M1 生效范围内实现了一个可验证的观测增量：SingBox supervisor 的 TUN observer 现在按协议/方向无关的**流量类别**发布累计 L3 包/字节观测，并投影到核心 Gateway view、Lite Web 与 Desktop Gateway 面板。它是 WP3/WP4/WP5 的观测计数切片，**不是** M1 全量完成、不是路由结果证明，也不代表已经通过真实 Xiaomi 9 / IPv6 LAN 验收。

- 基线：`origin/main` `dc9d228`（功能分支从 `236fb43` 开始，合并前 rebase 到最新 main）
- 分支：`feat/min86-flow-class-counters`
- 相关既有证据：[PR #87 IPv6 切片](https://github.com/mbpz/proxybot/pull/87)、[MIN-86 IPv6 root 报告](2026-12-31-min86-ipv6-gateway.md)、[ADR-0022](../adr/0022-full-device-traffic-coverage-and-capture-layers.md)、[T15 收口检查点](2026-12-31-min86-t15-closeout.md)

## 1. 实现内容

### 1.1 稳定的流量类别（`proxybot-core`）

新增 `FlowClass`（15 个固定类别，serde 键稳定）与 `FlowClassCounter { packets: Option<u64>, bytes: Option<u64> }`，并作为 `FlowEvidenceCounters.per_class: BTreeMap<FlowClass, FlowClassCounter>` 加入（缺省为空 = unknown，不伪造零）。类别为：

- IPv4 TCP 80 / 443 / other；IPv4 UDP 53 / 443 / other；IPv4 other
- IPv6 TCP 80 / 443 / other；IPv6 UDP 53 / 443 / other；IPv6 ICMPv6；IPv6 other

分类只使用已验证的 IP 版本/协议/目的端口：缺失或未证成的端口（例如分片）不会猜测端口；TCP/UDP 缺端口、未知传输协议、ICMPv4 以及其他 IPv4/IPv6 协议按对应 `*_other` 保守归桶；只有 IP 版本未知时才返回 `None`。因此每个有效 L3 包恰好进入一个类别，per-class 包/字节之和（当 collector 正在发布逐类数据时）与 `l3_packets/l3_bytes` 一致。该不变式由现有 malformed extension/AH/fragment 路径的回归测试验证。

### 1.2 TUN collector 与兼容性（`proxybot-engine`）

- `TunFlowCollector` 在每次有效 IP 包 ingest 时累计对应类别的 packets/bytes；`mark_unavailable()` 清空类别计数；未收到有效包或 unavailable 时 `per_class` 为空（未知），收到有效包后为 0 的类别显式 `Some(0)`（与既有 `l4_flows=Some(0)` 语义一致）。
- 旧 JSON/旧 state 缺少 `per_class` 时默认空 map；旧字段与 `summary()` 字符串保持不变。WireGuard runtime 的现有 aggregate snapshot 继续为空 per-class（未知，不伪造），不改变 WireGuard 采集/策略。
- root validation 的 `flow_state_check` 已扩展允许并校验 `per_class`（类别键集合、每项仅有 `packets/bytes`、值为 null 或非负整数），避免新字段导致 root 状态校验误报；不弱化任何既有计数/records 断言。

### 1.3 产品投影

- `GatewayFlowCountersView` 增加 `per_class`（只含类别聚合，不含端点、端口、payload）；`GatewayStatus`/`/api/gateway/status` 与 Desktop model 自动携带。
- Lite Web `gateway-ui.js`/`index.html` 新增 “Observed L3 packets / bytes by class (entering the TUN; not forwarding or drop proof)” 表格；Desktop Gateway 面板新增 `d5-gateway-flow-classes` 行。显示语义保持 `scope=l3_l4_metadata_only`、`application_plaintext=false`、不声称 forwarded/dropped/decrypted。
- 当前观测仍不提供 per-flow 端点持久化或逐流记录；`FlowOutcome` 保持 `Unknown`（进入 TUN 只证明观测，不证明后续转发/丢弃）。路由结果/DNS/QUIC/条件明文/IPv6 LAN/真机证据仍属于 M1 WP3–WP7 的后续工作。

## 2. 验证

本轮本地通过的确定性测试（未本地 release build/package/tag/publish）：

- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-core --lib flow`：9 passed（新增类别覆盖、未知协议归 other、per-class serde/unknown 测试）。
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::flow_collector`：17 passed（新增 IPv4/IPv6 类别覆盖、malformed extension/AH/fragment 的 per-class 总和 == L3 总数回归）。
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-core --test contract gateway_flow_evidence`：1 passed（聚合-only view 不泄端点/records/payload，带 per_class）。
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::ui`、`gateway::tun_capture`、`gateway::run`：8 / 10 / 47 passed。
- `node minimal/web/ui-regression.test.cjs`：14 passed（新增 class_rows 渲染断言）；`node minimal/web/tls-hints.test.cjs`：5 passed。
- `cargo test --locked --manifest-path desktop/Cargo.toml`：85 + 8 passed。
- `cargo test --locked --manifest-path minimal/Cargo.toml`：46 + 8 + 3 passed。
- `bash -n .github/scripts/gateway-root-validation.sh`：通过；`cargo fmt --check` 覆盖改动文件。

后续 root/CI 证据（合并前必须补）：该分支的 Gateway root validation 需验证新 `flow_state_check` 与既有 PF/TUN/handoff/IPv6/清理断言；当前 main 的 root failure 正在由独立 PF token 修复处理，不能用本切片的本地结果代替。

## 3. 诚实边界与未完成项

- 本切片只增加**观测计数**；不证明 forwarding/relaying/dropping 结果，不实现 DNS/QUIC 查询/明文，不改变条件明文 CA/pinning 逻辑，不补齐真实 IPv6 LAN/RA/手机 IPv6，不新增 per-flow 产品持久化/DB 记录。
- `per_class` 仅反映实际进入 TUN 的有效 IP 包；不能证明未进入 TUN 的流量不存在；采集源 unavailable/unknown 时保持 unknown。
- 真实 Xiaomi 9 / 标准 Wi-Fi 静态 Gateway / 真实 root 证据仍在 MIN-77、MIN-85、MIN-86 的后续验收中；本分支不把本地测试写为真机 PASS。
