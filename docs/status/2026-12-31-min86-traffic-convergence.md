# MIN-86 / FULLTEST-T15 全流量产品缺口收敛报告

日期：2026-12-31
分支：`feat/min86-m1-wp2-flow-evidence-schema`
提交：`ac1cabb`、`824a334`、`4c2f5a3` 及本报告 CI 结果回填提交
Draft PR：<https://github.com/mbpz/proxybot/pull/61>
主设计：[ADR-0022](../adr/0022-full-device-traffic-coverage-and-capture-layers.md)

## 结论

产品负责人已对“抓包层级”明确回答“按照这个继续”，上下文是建议的分层验收。
本轮据此记录 **owner decision = M1**：范围内所有流量至少具备 L3/L4 包/流
元数据；仅信任用户 CA 且不 pinning 的 HTTP/HTTPS 提供应用层明文；
pinned/E2E 仅元数据。范围边界沿用 ADR：只覆盖确实发往 ProxyBot
Wi-Fi-only gateway 的互联网流量；蜂窝、同 LAN、组播/广播、发往 VPN 端点、
未到网关流量明示排除，除非另行设备管理。

WP0 因此已解决。WP1 策略分类已合入 main（PR #60）。本轮 WP2 只落地了
**不接运行路径的 L3/L4 证据契约切片**：类型、兼容默认值、`Option<u64>`
计数、未知/新鲜度状态、有界内存缓冲和假后端单元测试。真实采集器尚未实现，
没有接入 `GatewayUiStatus`、`TrafficObservability`、引擎状态或 SQLite，
没有修改 pf/TUN/NAT/WireGuard loop/sing-box 配置。因此当前产品仍不能宣称
已经采集全部范围内流量，也不能把 status 中的路由策略当成采集证据。

M1 不是全量明文授权，也不是“HTTP 443 成功即全流量通过”。M2 与 P 未被选择；
P 在普通用户约束下仍技术不可行，不能被静默替代。

## Owner 决策记录

- **历史裁决 A：** 保留“全部手机流量经 ProxyBot 并完成抓包”的字面目标。
  它不把“抓包”改写为 L3/L4 元数据，也不构成更窄验收层级的授权。
- **本轮裁决 M1（分层元数据 + 条件明文）：**
  - 范围内所有发往 ProxyBot Wi-Fi-only gateway 的互联网流量：至少 L3/L4
    包/流元数据（routing + observation）。
  - HTTP/HTTPS：仅客户端信任用户 CA 且不 pinning 时提供应用层明文；
    pinned/E2E 仅元数据。
  - 普通用户约束不变：不要求 root/ADB、系统 CA、修改应用或关闭 TLS 校验。
- **明示排除：** 蜂窝、同 LAN、组播/广播、发往 VPN 端点、未到网关的流量；
  除非另行设备管理。IPv6 绕过不是排除项，而是待补齐缺口。
- **未选：** M2（仅元数据）与 P（全量明文）均未选择；P 仍不可行。
- **未授权：** 全量明文、绕过 pinning、修改系统安全设置、改变未确认的
  pf/TUN/NAT 路由；WP0 裁决本身不创建采集器，也不关闭 MIN-86/T15。

## 当前不可绕过的技术/产品缺口

- 范围：Mac 只能观察手机发给 ProxyBot Wi-Fi 网关的互联网流量；蜂窝、
  同 LAN、组播/广播、发往 VPN 端点的流量不受 Mac 控制，需明确排除
  或另做设备管理约束。
- IPv4：SingBox 仅 TCP/80 进入透明抓包适配器、TCP/443 进入 HTTP MITM；
  其他 TCP/UDP 走 direct/未知，无应用记录；WireGuard 仅接受 IPv4 TCP
  80/443 和指定 DNS 地址的 UDP/53，其余被丢弃。丢弃计数不是抓包。
- IPv6：SingBox 的 pf `inet` route-to 不转发 IPv6，实际绕过 Mac；
  WireGuard 丢弃并计数。两条路径都不满足全流量目标。
- DNS/QUIC/其他 UDP：没有查询内容或 QUIC 明文；阻断 QUIC 只是要求回退，
  不能证明回退成功，也不是 QUIC 解密。
- 状态语义：现有 `captured/inspected` 仅说明进入抓包/TLS 交接路径，不保证
  pinning、用户 CA、非 HTTP 协议下产生明文记录。SingBox 无可靠分类计数，
  只能 unknown，不能伪造零。
- WP2 现状：`crates/proxybot-core/src/flow.rs` 只有契约和内存缓冲，没有任何
  生产采集源调用；`FlowEvidenceSnapshot::unavailable()` 是当前唯一形态，
  所有计数/时间均为 `None`、freshness 为 `unknown`。它没有进入任何 status DTO。

完整矩阵见 ADR-0022；关键行如下：

| 类别 | 当前 SingBox / WireGuard | 当前生产可观测 | 普通用户约束下可行 |
| --- | --- | --- | --- |
| IPv4 TCP 80/443 HTTP(S) | 进入抓包 / 进入抓包 | HTTP 记录；HTTPS 受 CA/pinning 条件限制 | L3/L4；受信无 pinning 时 HTTP 明文 |
| IPv4 其他 TCP | direct / blocked | SB 无；WG 聚合丢弃 | L3/L4；明文协议解析；TLS 受 CA/pinning 限制 |
| IPv4 UDP/53 | direct / relay | SB 无；WG 查询计数无内容 | 可采集明文 DNS；DoH/DoT 另算 |
| IPv4 UDP/443 QUIC | direct 或 block / blocked | SB 无；WG 丢弃计数 | 包/流元数据；解密需 QUIC MITM 且受 CA/pinning 限制 |
| 其他 UDP、非 TCP/UDP | direct/未知 / blocked | 基本无；WG 聚合丢弃 | 需真实转发后做 L3/L4 |
| IPv6 | 绕过 / blocked | 无或聚合丢弃 | 必须先补 IPv6 数据面 |
| 蜂窝、同 LAN、组播、未到网关 | 不经过 ProxyBot | 无 | Mac 无法强制，需明确排除 |

## 可实现工作包（按依赖排序）

| 包 | 依赖 | 状态与内容 |
| --- | --- | --- |
| WP0 | 无 | **已解决**：owner 选择 M1，范围/排除/pinned/E2E 边界见 ADR-0022。 |
| WP1 | 无 | **已合入 main**：策略模型补 `tcp_other`/`ipv4_other`；旧 JSON 默认 unknown；不声称 captured/decrypted。 |
| WP2 | WP0 | **进行中（仅 schema slice）**：`flow.rs` 定义 L3/L4 证据类型、`Option<u64>` 计数、freshness、有界内存缓冲；真实 WireGuard/sing-box 采集器、持久化/privacy 决策、状态接线与引擎集成测试仍未实现。 |
| WP3 | WP2 | 补全 IPv4 其他 TCP/UDP/非 TCP/UDP 路由与观测；root TUN/pf 与真机证明无绕过。 |
| WP4 | WP3 | DNS/QUIC 观测与策略；阻断报告回退/失败，不冒充抓包。 |
| WP5 | WP2 | IPv6 数据面：真实转发并观测，或明确 fail-closed；IPv6-only/双栈验收。 |
| WP6 | WP2（仅选择 M1 时） | 条件 TLS/HTTP 明文与 pinning 失败分类；禁止绕过 pinning。 |
| WP7 | WP2–WP6 | CI 产物下的 root/TUN/pf 与 Mi 10 全矩阵验收。 |

## 本轮实际提交与验证

- `crates/proxybot-core/src/flow.rs`：新增 `EvidenceLayer`、`FlowTuple`、
  `FlowRecord`、`FlowEvidenceCounters`、`FlowEvidenceSnapshot`、
  `FlowEvidenceBuffer` 等纯契约类型；所有字段 `serde(default)`，未知
  计数器保持 `None`，不存 payload；6 个单元测试覆盖默认值/部分 JSON、
  tuple 分类、协议号、unknown 语义、有界保留和假后端 L3/L4 输出。
- `crates/proxybot-core/src/lib.rs`：导出 flow 契约。
- `crates/proxybot-core/src/identity.rs`：修正 `IdentitySource::WireGuardPeer`
  的 serde 拼写为既有持久化值 `wireguard_peer`（原为 `wire_guard_peer`），
  不改变 WP1/DTO 含义。
- `docs/adr/0022-full-device-traffic-coverage-and-capture-layers.md`、
  `docs/adr/README.md`、`docs/gateway-beta.md`、本报告：记录 owner M1、
  WP0 已解决、WP2 仅 schema slice 且无真实采集器。
- `.github/workflows/minimal-ci.yml`：将 `crates/**` 加入 `push` 与
  `pull_request` 的 `paths`。minimal 依赖 `proxybot-core`/`proxybot-engine`，
  此前仅改 crates/docs 的分支不会触发托管检查；本次不改任何测试断言。
  推送后由本 PR head 触发 Minimal CLI CI。
- 测试：`cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-core`
  通过 13 unit + 18 contract；`proxybot-engine` 的 `gateway::ui` 7 项、
  `engine_contract` 5 项、`gateway_compat_contract` 1 项全部通过；
  `rustfmt --check` 通过改动 core 文件；`bash .github/scripts/test-validate-release-tag.sh`
  通过 11 项（PASS=11）。
- 托管检查：CI paths 修复提交 `4c2f5a3` 推送后，PR #61 head 已触发
  `Minimal CLI CI`（run 52910591415），macOS `Minimal CLI tests and package`、
  Windows `Windows CLI tests and package` 与
  `Supply-chain advisories, licenses, and sources` 三个 job 全部通过；
  本地不执行 release build/package 或打包。
- 未运行且未声称：release build/package、root/TUN/pf、WireGuard socket、
  真实 sing-box 采集、真机 Mi 10 验收。
- 未修改 Linear，未合并，未发布。

## 下一步实现入口

1. **WireGuard 真实采集器：** 在
   `crates/proxybot-engine/src/gateway/wireguard_runtime.rs` 的解密包循环和
   `classify_ipv4_packet` 旁路中维护有界流表，填充 `FlowRecord`（设备身份取
   已验证 peer，协议/端点/端口取真实包，packets/bytes/时间仅在实际观察时填），
   复用 `FlowEvidenceBuffer`；不要从聚合计数反推单流，不要把丢弃当抓包。
2. **SingBox 真实采集源：** `crates/proxybot-engine/src/gateway/run.rs`、
   `singbox_config.rs`、`transport.rs` 目前没有可信分类计数；需要评审并实现
   宿主 TUN 观察器或 sing-box connection API，未接入前保持 `None/unknown`。
3. **状态/UI 接线：** 只有真实采集源就绪后，才在
   `crates/proxybot-core/src/gateway.rs` 与
   `crates/proxybot-engine/src/gateway/ui.rs` 增加显式 flow evidence 字段，
   并区分“路由已配置 / 观测到流 / TLS 握手完成 / HTTP 记录已存”；不得用
   `TrafficInspection::inspected` 代替采集证据。
4. **保留/隐私与持久化：** 先确定有界保留容量、脱敏与持久化政策，再决定
   SQLite schema 迁移；本切片不写入任何 payload、凭据或证书。
5. **验收：** 先补引擎级假后端集成测试（分类、上限、freshness、None、
   重启/清理），再在 CI 产物下执行 root/TUN/pf 与 Mi 10 的真机矩阵。

## 仍需 root/Mi 10 的验收边界

- root/TUN/pf：WP3 其他 IPv4 TCP/UDP/非 TCP 路由与无绕过、WP4 DNS/QUIC
  策略、WP5 IPv6 route-to/TUN/netstack；必须由授权 root macOS VM/TUN/pf
  路径验证。
- Mi 10 真机：Wi-Fi-only 配置、IPv4/IPv6/双栈、TCP 80/443/其他端口、UDP/53、
  UDP/443、非 TCP/UDP、受信/未受信用户 CA、pinned 应用、重启/清理。必须
  使用 CI 已发布产物，逐行记录 PASS/BLOCKED/UNEXECUTED；本地不跑
  release build/package/tag/publish。
- 当前本轮不访问手机/ADB，不启动 root Gateway，不申请系统权限；上述边界
  全部保持未执行/未声称。

## 当前停止点

WP0 已由 owner M1 解决；WP2 已提交 L3/L4 schema slice 与兼容测试；
真实采集器和运行路径接线仍是下一个独立 PR。没有数据面改动，也没有全流量
抓包完成声明。
