# MIN-86 WP2b — root supervisor TUN 数据源与聚合状态切片

日期：2026-12-31。基线：`main@e6abdf2`（PR #74 的 bounded TUN flow
kernel 已合入）。范围：把无载荷的 TUN 观测数据源接到普通 Wi‑Fi-only
SingBox Gateway 的 root supervisor 生命周期，并且只持久化聚合计数与
freshness。本切片不修改 Linear、不合并 PR，也不做 release 构建/打包。

## 结论

`crates/proxybot-engine/src/gateway/tun_capture.rs` 新增可注入的
`TunPacketSource` 抽象、macOS pcap/BPF 实现、链路层剥离与可信上下文解析；
`run.rs` 的 supervisor 在 `wait_tun` 与 `ifconfig` 成功后、`install_pf`
之前打开 TUN 捕获，在 `restore_network` 移除 pf 路由之后关闭捕获。数据包
只以受限的头部前缀进入现有 `TunFlowCollector`，产出 L3/L4 元数据；逐流
端点与 payload 不进入 supervisor 状态或日志。

这补全了流量观测基础设施，**不是**应用层明文、全流量验收或 IPv6 完成。
`FlowOutcome` 仍为 `unknown`；进入 TUN/被观测不证明 sing-box 最终
forwarded/relayed，也不证明 HTTP/HTTPS 解密。

## macOS 机制与权限边界调查

在本机 macOS（arm64，当前会话 uid 501）只做了只读探测，未使用 root/BPF
抓包、未操作手机或 ADB、未申请权限：

- `/dev/bpf*` 为 `root:wheel` 模式 `0600`；用户虽在 `access_bpf` 组，
  以当前 uid 打开 `/dev/bpf0`/`bpf1` 返回 `EACCES`（`Permission denied`）。
- `/usr/sbin/tcpdump -D` 能列出 `utun0`…`utun7`，但对 `utun0` 非 root
  抓包返回 `tcpdump: (cannot open BPF device) /dev/bpf0: Operation not
  permitted`。因此真实 TUN BPF 观测只能由已有 root supervisor 打开。
- 第二个进程不能共享 sing-box 的 `PF_SYSTEM`/`com.apple.net.utun_control`
  datagram 单元；现有 TUN 所有者已经独占读取它。宿主 BPF/pcap 挂在 TUN
  接口上是 supervisor 侧可用的观察点。
- macOS 的 TUN 接口实际链路类型不能假定为 Ethernet；可能为 `DLT_NULL`
  （4 字节地址族）、`DLT_RAW`（直接 IP）等。实现读取 pcap 报告的
  `get_datalink()` 并严格支持 `NULL`/`LOOP`/`RAW`/`IPV4`/`IPV6`/`ETHERNET`；
  其他类型或地址族/IP 版本不一致直接判为“不可用”，绝不猜测链路层。
- 本地可测试机制是无 root 的脚本化 `TunPacketSource`（测试内用 channel
  驱动真实 worker/collector），而不是伪称完成了真实 utun 抓包。真实
  utun/BPF 的运行证据仍需授权 root/TUN 环境（见下）。

## 实际接线

- **启动顺序**：supervisor 在 `wait_tun` 成功、`ifconfig ... inet ... up`
  成功后，`install_pf` 之前创建 `TunFlowHandle::open_pcap(&args.tun,
  resolver)`，并立即把聚合 freshness/error 写入 `state.json`；若捕获打开
  失败，记录 `flow_capture_error` 与 `unavailable` freshness，但不阻断
  既有路由生命周期。
- **关闭顺序**：stop、sing-box child 退出（含 signal）/crash、或心跳发现
  PF 失效时，先执行 `restore_network` 移除 pf anchor/route-to，再调用
  `stop_flow_observation` 关闭观测源。正常关闭保留上次聚合计数并标记
  `stale`；读取失败/worker panic/open failure 则清空计数并标记
  `unavailable`，同时记录非端点错误字符串。
- **心跳**：supervisor 心跳（2 秒）及状态变化时把 `flow_evidence` 聚合
  快照写入 `state.json`；采集器错误转换在 200ms 循环中被及时发现并持久化。
- **panic/error cleanup**：采集 worker 用 `catch_unwind` 包住读取循环，
  panic 转为 `unavailable` + 错误；`TunFlowSession` 的 `Drop` 设置 stop
  标志、join worker 并标记 `stale`。supervisor 在 `install_pf` 失败等错误
  返回路径上也显式停止观测源。
- **可信上下文**：使用已有 LAN CIDR、`--client-ip` 与已校验设备注册表
  (`Device.source_ip_cidr -> device_key`)。方向只由 LAN/设备范围推导；
  注册设备匹配时身份为 `device_key` + `tun_source_ip` + `inferred`，
  未注册源不猜设备；IPv6 在 inet6 数据面完成前方向/身份保持 unknown。
- **状态 IPC**：`state.json` 新增 `flow_evidence`（聚合快照）与
  `flow_capture_error`；`write_state` 在序列化前强制清空 `records`，作为
  纵深防御。`gateway status` 打印 `flow {summary}`（freshness + L3/L4
  聚合计数）。逐流明细只保留在 root supervisor 的有界内存中，本切片未
  新增逐流 IPC/UI/SQLite 暴露。
- **数据边界**：pcap 配置 `snaplen=256`、`buffer_size=256 KiB`、
  `timeout=100ms`、非 promiscuous、过滤 `ip or ip6`（不启用 immediate
  mode，以便空闲关闭时读超时能让 worker 复查 stop 标志并在约一个读取周期
  内退出）；剥离链路层后仅将网络层前缀与已验证的声明长度送入
  `TunFlowCollector::ingest_captured`。`flow_collector.rs` 新增
  `ingest_captured(packet, wire_len, context)`：当 snaplen 截断 payload 时，
  仍用 IP 声明长度与抓取线长验证并产出诚实的 L3/L4 元数据；不把截断的
  TCP/UDP 头伪造成端口，不把不一致的声明长度当作有效字节。没有任何
  payload、帧字节、证书、凭据或端点列表写入状态/日志；`outcome` 保持
  `unknown`。

## 已接线与尚未接线

**已接线**

- 普通 Wi‑Fi-only SingBox Gateway root supervisor 的启动/心跳/停止/child
  crash/PF failure/open/read/panic 清理路径；
- macOS `PcapTunSource`（真实 BPF/pcap 源）+ 可注入测试源；
- supervisor `state.json` 聚合字段与 `gateway status` 聚合摘要；
- 受限 snaplen 下的截断前缀 L3/L4 解析与负例测试。

**尚未接线/未验证**

- 未在授权 root macOS VM/TUN/pf 上验证真实 `utun` 的 pcap 链路类型、抓包
  可见性、所有范围内 IPv4 流量与停止恢复；本机仅做了非 root 权限探测。
- IPv6/inet6 路由与观测仍未实现；IPv6 当前在 resolver 中保持 unknown。
- 路由结果（sing-box 最终 forward/relay/drop/reject）、与 Clash API 的
  富化、应用层 TLS/HTTP 明文仍未接入。
- UI (`GatewayUiStatus`/`TrafficObservability`) 与 SQLite 长期查询/持久化
  仍未接入；本切片只补 supervisor 状态聚合。
- Xiaomi 9 逐类流量矩阵未执行；未用任何 L3/L4 元数据声称全流量或明文
  抓包已验收。

## 验证

以下均为本地轻量 debug 测试/clippy；未执行 release build/package/tag。

- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::flow_collector`：**16 passed**（含新增截断前缀 IPv4/IPv6 L3/L4 与负例）。
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::tun_capture`：**8 passed**（链路层剥离、上下文、start/live idle、受限前缀、stale stop、read failure、worker panic、Drop 清理、open failure）。
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::run -- --skip start_rejects_a_lease_held_by_the_other_backend`：**39 passed**；覆盖生命周期状态同步、stop/child crash/PF failure 终止 freshness、聚合-only 状态 JSON、旧 state 兼容与既有 supervisor 测试。本机另有进程持续持有共享 Gateway backend lease，使该既有 lease 测试单独运行时受外部环境干扰（`Busy { holder: Some(LeaseRecord { backend: WireGuard, owner: "wireguard-transport", pid: 43680 ... }) }`）；未修改该测试，CI 干净环境将重新验证。
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-core flow::tests`：**7 passed**。
- `cargo clippy --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib --no-deps -- -D warnings`：通过。
- `cargo fmt --manifest-path crates/Cargo.toml --all -- --check` 与 `rustfmt --edition 2021 --check minimal/src/gateway_run.rs`：通过。
- `cargo test --locked --manifest-path minimal/Cargo.toml`：**45 passed + min39_profile 8 passed**（含 `gateway_transport_policies_counters_and_snapshot_match_lite`）。
- `python3 minimal/tools/generate_license_inventory.py --check`（使用临时可写 `CARGO_HOME` 的 locked fetch）：`LICENSE_INVENTORY_CHECK: OK`；`cargo deny --manifest-path minimal/Cargo.toml --config deny.toml check advisories licenses sources`（pinned cargo-deny 0.22.3）：`advisories ok, licenses ok, sources ok`；`.github/scripts/test-release-assets-and-signing.sh`：`PASS=7`。新增 engine 的 macOS `pcap` 依赖后按生成器重建了 `THIRD_PARTY_INVENTORY.json`/`THIRD_PARTY_SBOM.cdx.json`/`THIRD_PARTY_LICENSES.md`（仅 lockfile SHA 更新），未手改哈希。
- 未运行：release build/package、root/TUN/pf、真实 BPF 抓包、手机/ADB、Xiaomi 9 矩阵；未修改 Linear，未合并。

## 下一步最小切片

1. 在授权 root macOS VM/TUN/pf 上用 CI 工件验证 supervisor 打开真实 `utun`
   的 pcap 链路类型、BPF 权限、双向 IPv4 包是否被观测到，以及 stop/crash/PF
   failure 后证据 freshness 与网络恢复顺序。
2. 单独实现 IPv6 `inet6` 数据面与对应解析/身份/方向上下文，再补 IPv6
   L3/L4 观测；不能把 IPv6 解析存在当成产品 IPv6 覆盖。
3. 增加路由结果来源（sing-box 规则/连接结果或受信事件）时才允许把
   `unknown` 升级为 forwarded/relayed/dropped；当前不得伪造这些值。
4. 再决定 UI 聚合投影与 SQLite 聚合/逐流政策；逐流端点若未来暴露，需独立
   的隐私/IPC 审批与脱敏测试。
5. 最后用 Xiaomi 9 受控端口执行逐类真实流量与停止/恢复清理矩阵，保持用户
   裁决 A 与 M1 的边界说明，不把本切片写成全流量验收。
