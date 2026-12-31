# MIN-86 / FULLTEST-T15 全流量产品缺口收敛报告

日期：2026-12-31
分支：`feat/min86-traffic-policy-coverage`
提交：`53e46e9` 及后续文档澄清提交
Draft PR：<https://github.com/mbpz/proxybot/pull/60>
主设计：[ADR-0022](../adr/0022-full-device-traffic-coverage-and-capture-layers.md)

## 结论

本轮完成了三项工作：建立流量类别 × 当前路径 × 可观测层级矩阵；把
pinning/端到端加密的可捕获边界写成约束；把可实现缺口拆成按依赖排序的
WP0–WP7 工作包。实际代码只落地 WP1：补齐策略模型中此前完全不存在的
`tcp_other` 与 `ipv4_other`，没有修改 pf/TUN/MITM/WireGuard 数据面。

本轮没有、也不会把任何抓包层级写成已获用户授权。

## 用户原裁决 A 与必须重新确认的冲突

用户对 MIN-86/T15 选择 A，字面目标是：保留“全部手机流量经 ProxyBot 并
完成抓包”的目标。该裁决是目标/范围裁决，不是把“抓包”改写成 L3/L4
元数据、也不是接受某个更窄验收层级的授权。

当前实现无法兑现“所有流量、所有应用均应用层明文”的字面目标：

- 普通用户约束下，应用 pinning 会拒绝 ProxyBot CA；绕过需要 root/ADB、
  系统 CA、修改/注入应用或关闭 TLS 校验。
- 即使 TLS MITM 成功，也只能得到传输层外壳内的 HTTP 明文；应用层端到端
  内容仍是密文，ProxyBot 没有端点密钥。
- 因此“L3/L4 包/流元数据”与“全部流量应用层明文”是逻辑冲突的两个目标，
  必须由产品负责人重新确认，不能由实现、监督者或跳过问题来替代。

可讨论的边界（均未获授权）：

- **M1（分层元数据 + 条件明文）：** 全部范围内流量做到 L3/L4 元数据；只有客户端信任用户 CA 且不
  pinning 的 HTTP/HTTPS 才提供应用层明文；pinned/E2E 仅元数据。
- **M2（仅元数据）：** 只承诺 L3/L4 元数据；HTTP/TLS 明文是独立可选能力，不计入全流量
  验收。
- **P（全量明文）：** 要求所有流量（含 pinned/E2E）明文。该要求在普通用户、不 root、
  不修改应用的约束下技术不可行；若坚持该字面目标，必须重新协商产品范围
  或技术约束，不能用 M1/M2 静默代替。

本轮已向用户提出问题，但用户跳过了选择。**跳过不等于同意任何一个选项。**
在用户明确重新确认前，M1、M2、P 均不构成授权；WP0 之后
（WP2 及以后）保持阻塞。原字面目标 A 继续保留，不将它降级为“HTTP/443
通过即全流量通过”。

## 当前不可绕过的技术/产品缺口

- 范围：Mac 只能观察手机发给 ProxyBot Wi-Fi 网关的互联网流量；蜂窝、
  同 LAN、组播/广播、发往 VPN 端点的流量不受 Mac 控制，需用户明确排除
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

完整矩阵见 ADR-0022；关键行如下：

| 类别 | 当前 SingBox / WireGuard | 当前可观测 | 普通用户约束下可行 |
| --- | --- | --- | --- |
| IPv4 TCP 80/443 HTTP(S) | 进入抓包 / 进入抓包 | HTTP 记录；HTTPS 受 CA/pinning 条件限制 | L3/L4；受信无 pinning 时 HTTP 明文 |
| IPv4 其他 TCP | direct / blocked | SB 无；WG 聚合丢弃 | L3/L4；明文协议解析；TLS 受 CA/pinning 限制 |
| IPv4 UDP/53 | direct / relay | SB 无；WG 查询计数无内容 | 可采集明文 DNS；DoH/DoT 另算 |
| IPv4 UDP/443 QUIC | direct 或 block / blocked | SB 无；WG 丢弃计数 | 包/流元数据；解密需 QUIC MITM 且受 CA/pinning 限制 |
| 其他 UDP、非 TCP/UDP | direct/未知 / blocked | 基本无；WG 聚合丢弃 | 需真实转发后做 L3/L4 |
| IPv6 | 绕过 / blocked | 无或聚合丢弃 | 必须先补 IPv6 数据面 |
| 蜂窝、同 LAN、组播、未到网关 | 不经过 ProxyBot | 无 | Mac 无法强制，需明确排除 |

## 可实现工作包（按依赖排序）

| 包 | 依赖 | 内容与验收 |
| --- | --- | --- |
| WP0 | 无 | 用户重新确认证据层级、范围与排除项；未确认不得开始 WP2 |
| WP1 | 无 | 策略模型补 `tcp_other`/`ipv4_other`；旧 JSON 默认 unknown；不声称 captured/decrypted |
| WP2 | WP0 | 流/包证据模型与采集器；计数为 `Option<u64>`；SB 需真实采集源；不存 payload |
| WP3 | WP2 | 补全 IPv4 其他 TCP/UDP/非 TCP/UDP 路由与观测；root TUN/pf 与真机证明无绕过 |
| WP4 | WP3 | DNS/QUIC 观测与策略；阻断报告回退/失败，不冒充抓包 |
| WP5 | WP2 | IPv6 数据面：真实转发并观测，或明确 fail-closed；IPv6-only/双栈验收 |
| WP6 | WP2（仅选择 M1 时） | 条件 TLS/HTTP 明文与 pinning 失败分类；禁止绕过 pinning |
| WP7 | WP2–WP6 | CI 产物下的 root/TUN/pf 与 Mi 10 全矩阵验收 |

## 实际提交与验证

- `crates/proxybot-core/src/traffic.rs`：新增 `tcp_other`、`ipv4_other` 与
  兼容测试。
- `crates/proxybot-core/src/gateway.rs`、`crates/proxybot-engine/src/gateway/ui.rs`：
  状态 DTO 映射与新字段断言。
- `docs/gateway-beta.md`、`docs/adr/README.md`、ADR-0022。
- 测试：core 7 unit + 18 contract；engine gateway UI 4；engine transport 1；
  Lite WireGuard 状态行 1，全部通过。
- 未运行且未声称：release build/package、root/TUN/pf、WireGuard socket、
  真机 Mi 10 验收。
- 未修改 Linear，未合并，未发布。

## 建议 Linear 子 issue

1. **MIN-86: 重新确认全流量抓包证据层级与范围**
   - 验收：明确用户重新裁决 M1、M2 或 P；若选 M1/M2 记录范围与排除项；
     若坚持 P，记录技术不可行并重新协商约束；在裁决前 WP2+ 阻塞。
2. **MIN-86: 展示完整 IPv4 策略分类（WP1）**
   - 验收：合入 PR #60；SB/WG 的 `tcp_other`/`ipv4_other` 正确；旧状态
     默认 unknown；无虚假 captured/decrypted。
3. **MIN-86: 建立流/包证据模型与采集器（WP2）**
   - 验收：有真实采集源、`None` 语义、假后端/边界测试；不存 payload。
4. **MIN-86: 补全 IPv4 其他 TCP/UDP 路由与观测（WP3）**
   - 验收：分类计数与实际转发一致；root/真机无绕过证据。
5. **MIN-86: DNS/QUIC 观测与策略（WP4）**
   - 验收：DNS 查询可见；QUIC 有流/丢弃证据；阻断不写成抓包或解密。
6. **MIN-86: IPv6 不绕过数据面（WP5）**
   - 验收：IPv6 route-to/TUN/netstack 或 fail-closed；IPv6-only 真机验收。
7. **MIN-86: TLS/HTTP 条件明文与 pinning 失败分类（WP6）**
   - 验收：仅选择 M1 时；未信任 CA/pinning 无明文记录但保留流证据；无绕过。
8. **MIN-86: root/TUN/pf 与 Mi 10 全矩阵验收（WP7）**
   - 验收：使用 CI 产物逐行记录 PASS/BLOCKED/UNEXECUTED；无本地发布。

## 当前停止点

WP1 与 ADR/报告已提交，draft PR 可审；由于用户尚未重新确认证据层级，
不进入任何数据面修改。
