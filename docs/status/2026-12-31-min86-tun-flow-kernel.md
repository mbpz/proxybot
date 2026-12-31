# MIN-86 WP2a — Wi‑Fi-only TUN 流量证据采集内核

日期：2026-12-31。范围：把外部 sing-box / Wi‑Fi-only Gateway 的真实原始 IP
数据包解析、有界聚合与状态语义做成可测试的 engine 内核；本提交不接 BPF/pcap、
root supervisor、状态 IPC 或 Xiaomi 9 真机路由。

## 结论

新增 `proxybot-engine::gateway::flow_collector`，提供
`TunFlowCollector::ingest(packet, context)`。它只接收从 IPv4/IPv6 头开始的网络层
字节，复用 `proxybot_core::{FlowEvidenceBuffer, FlowRecord,
FlowEvidenceSnapshot}`，并遵守以下语义：

- 每个有效 IP 包至少形成一条 L3 观察，累计 IP 声明长度内的包数与字节；
  capture trailing padding 与 rejected IP 不进入 `observed_bytes`；
- 只有完整、未分片且长度自洽的 TCP/UDP 头才形成 `L4Flow` 五元组；
- 其他端口、UDP/53、UDP/443、ICMP、GRE 等非 TCP/UDP 协议仍形成 L3 记录，
  端口保持缺失，不把未知端口偷写为 0；
- IPv6 Hop-by-Hop、Routing、Destination、Fragment、AH 在边界内解析；
  非首片、截断/非法扩展头与非法 AH 不形成 L4；ESP/No Next Header 保持 L3；
- TCP data offset、UDP datagram length、IPv4 total length、IPv6 payload length
  均做一致性检查；畸形 TCP/UDP 降为无端口 L3，并由独立统计计数；IPv4 reserved/
  evil bit (`0x8000`) 也不会生成 L4 端口；
- `FlowOutcome` 永远是 `Unknown`。进入 TUN 证明包被观察到，不能由入口观察推断
  sing-box 最终 forwarded/relayed；
- 方向、设备 id、identity source 与 confidence 只取 capture source 提供的上下文，
  不从地址猜方向或身份；
- 记录按 layer、tuple、direction 与身份聚合；双方向流量形成两条方向记录，
  各自累计 packets/bytes；
- `FlowEvidenceBuffer` 保存最近使用的方向记录，容量硬上限 1024；热路径通过
  `iter_mut` 原地聚合、显式 `promote` 移至最新端，满表用 `pop_oldest` 淘汰最久
  未更新的记录，不克隆或重建整张流表；累计 L3/L4 包/字节不因淘汰回退；
- `l4_flows` 是当前保留的 L4 方向记录数，不是累计开流数或双向唯一流数；
- `mark_live`、`mark_stale`、`mark_unavailable` 显式控制 freshness；不可用时清空
  记录与发布计数，不保留伪 live/zero；
- `snapshot()` 只在进程内暴露有界明细；`aggregate_snapshot()` 清空 records，只保留
  freshness 与累计计数，供后续周期 daemon state 安全使用，避免复制 WireGuard
  首版把逐流端点落盘的隐私问题；
- 记录和 snapshot 不包含 payload、包字节缓冲、证书或密钥。累计 bytes 只是
  IP 头声明长度的尺寸元数据。

## 验证

- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-core flow::tests`：
  **7 passed，0 failed**，包含原地更新、promote 与 oldest eviction。
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine gateway::flow_collector`：
  **14 passed，0 failed**。覆盖 IPv4 TCP 其他端口与双方向聚合、IPv4 Fragment、
  UDP/53、UDP/443、ICMP、GRE、IPv6 Hop-by-Hop、Fragment、非法 AH、空 IPv6 No Next Header、
  jumbogram 未支持编码拒绝、截断/错误长度、reserved bit、trailing capture padding、
  1024 满表 10,000 次稳态原地更新、LRU 淘汰、零容量、身份/freshness、payload 不进入 JSON。
- `cargo clippy --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib --no-deps -- -D warnings`：通过。
- `cargo fmt --manifest-path crates/Cargo.toml --all`：已执行；diff check 通过。
- 未运行 release build/package；未操作 root、pf/TUN 或设备。

## 下一步接线（尚未实现）

1. WP2b：root supervisor 在 `wait_tun` 成功后、安装 pf 路由前打开 utun/BPF
   capture；剥离 pcap 链路层头，把网络层字节、时间、方向和已解析身份送入本内核。
2. stop/error/panic 清理必须调用 stale/unavailable 并回收 capture；状态只投影
   聚合与 freshness，逐流端点不得写周期 `state.json`。
3. IPv6 当前产品 pf 仍只有 `inet` route-to；本内核能解析 IPv6 不代表产品已经
   转发/观察到 IPv6。需独立 root/inet6 数据面切片。
4. 其他 IPv4 TCP/UDP 是否最终成功由 sing-box 路由结果证明；Clash API 只适合给
   长连接富化 host/rule/chain，不能替代 TUN 入口对短连接和 reject/drop 的全量观察。
5. 最后在 Xiaomi 9 用受控端口验证每类流量与停止/恢复清理，才可主张 M1 矩阵通过。
