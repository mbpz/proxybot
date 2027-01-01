# Xiaomi 9 普通 Wi‑Fi-only 真机收尾验证（2026-12-31）

> **收录说明（2027-01-01，DSH lead）**：本文件与 [脱敏结果](evidence/android-final-20261231/results.txt) 是 Xiaomi 9 `f1a524f0` 在 main `236fb43` / CI trial `52964473601` 上的历史真机实测记录（早于 PF token 修复 PR #90、TUN 自动选择/隔离 policy 修复 PR #100/#102、逐类 `per_class` 计数 PR #91 与最终 root 探针 PR #98/#104/#105）。保留它作为 TCP 非 80/443、UDP/53、其他 UDP、ICMP、默认/blocked QUIC、WSS 与恢复的史实证据；它不是当前最终代码的签收，也不替代 [MIN-86 收敛报告](2027-01-01-min86-t15-m1-convergence.md) 的最终 root/真机证据与 UNEXECUTED 边界。该轮 root CI 曾失败的问题已由后续 PR 修复并保留历史。

结论：**普通用户路径不需要安装 Android 应用；本轮用当前 `main` 的 CI 打包产物完成了无需手机端安装的透明 Gateway 主链路与可执行的逐类流量验证，并恢复了小米 9。** T15 的字面“全流量完整抓取”仍不能签收为 PASS：手机级 IPv6 在现有 LAN 无 IPv6 前缀，产品对非 80/443 流量只给聚合观测，没有逐流 outcome/persistence。

## 工件与边界

- 手机：Xiaomi 9 `cepheus`，serial `f1a524f0`，Android 11 / MIUI。
- 主机：macOS arm64，`en1 = 192.168.3.207/24`；测试前已有系统 `utun6`，因此使用产品 `--tun utun9` 做隔离验收。
- ProxyBot：只读使用 GitHub Actions arm64 trial 工件 run `52964473601`，head `236fb43e7cd91ac35c8e13ca2724ef0c923a23f5`；tar SHA-256 `c4bbf533eba3e8e92054d6ef1b733c1c3fb35639d285c425b5eafa6fec0bc174`，解包二进制 SHA-256 `3c2363a2bc3aa83ed08f627794a8095907be8c6cc8f9ec3b61d7fd101e420808`。未本地构建或打包。
- 外部未修改 GPL-3.0 `sing-box 1.14.4`：`/opt/homebrew/bin/sing-box`，构建标签含 `with_gvisor`。
- 用户明确当前产品路径为“电脑安装，手机只配置 Wi‑Fi”。过程中短暂安装的官方 WireGuard Android 测试客户端未用于连接、配置或产品验收，已卸载；高级 WireGuard VPN 矩阵不属于本轮普通产品验收。
- 脱敏证据：[results.txt](evidence/android-final-20261231/results.txt)。原始 CA 私钥、SQLite、下载 APK、截图与临时 Gateway 状态均已删除。

## 结果

| 面 | 结果 | 证据 |
| --- | --- | --- |
| 手机显式代理 | **既有 PASS，不重装旧 CA 重跑** | Desktop Preview.5 与 Lite 2.2.0 在同一 Xiaomi 9 上已有 HTTP、Chrome 用户 CA HTTPS、WSS、物理 QR 实扫证据；见 MIN-68/76/92 报告。MIUI 内置浏览器拒绝用户 CA 是已知限制。 |
| 普通 Wi‑Fi-only Gateway 启动 | **PASS（隔离 `utun9`）** | 默认 `utun6` 被主机既有系统 TUN 占用，sing-box 报 `resource busy`；改用 `--tun utun9` 后 `gateway: running`、child alive、PF active、TUN up、heartbeat live。此项是主机环境冲突，不是手机失败。 |
| 手机设置 | **PASS** | 标准 Wi‑Fi UI：静态 IP `192.168.3.235/24`、路由器 `192.168.3.207`、DNS `192.168.3.1`、代理无、无 VPN；不安装 ProxyBot 手机端。 |
| 透明 HTTPS 与身份 | **PASS** | Chrome 200；DB 为 `client=192.168.3.235`、`source_type=gateway`、`identity_source=tun_source_ip`、`confidence=inferred`，example.com 完整 577 B 响应，`resp_truncated=0`、error 空。 |
| 透明 WSS | **PASS（帧级）；归属有缺口** | `ws.postman-echo.com` c2s/s2c 各一条 24 B UTF-8 文本帧及两个 close 帧；Chrome 页面显示 `OPEN / ECHO:proxybot-gw-wss-20261231`。`ws_frames.client_ip` 记录为 handoff 对端 `127.0.0.1`，未回填手机 IP。 |
| 默认 QUIC 策略 | **PASS（行为）；仅聚合观测** | 政策 `quic=direct/uninspected`；`cloudflare-quic.com` HTTPS 200 完整 125961 B。受控 UDP/443 数据使 TUN 新增 1 个 L4 flow，但不产生应用层记录。 |
| `--block-quic` | **PASS（声明与回退）；仅聚合观测** | 状态为 `quic=blocked/uninspected`；同一 `cloudflare-quic.com` 经被捕获的 HTTPS/TCP 回退返回 200、125961 B。运行态 traffic outcome counters 仍为 unknown，不能从界面证明每个 UDP/443 包的最终 drop outcome。 |
| 非 80/443 TCP | **PASS（直通）；未做应用层抓包** | Chrome 经 Gateway 打开 `portquiz.net:8080`，页面明确报告已到达 8080；政策为 `tcp_other=direct/uninspected`，TUN 聚合 `l3_packets 1087→1264`、`l4_flows 129→149`。 |
| 非 443 UDP | **PASS（直通）** | WebRTC STUN 页面获得 `srflx` 公网映射 candidate；政策 `udp=direct/uninspected`。 |
| UDP/53 | **PASS（直通）；未做应用层抓包** | 手机向 `1.1.1.1:53` 的受控 datagram 进入 TUN 聚合；政策 `dns=direct/uninspected`。原始 DNS 响应不用于签收。 |
| ICMP | **PASS（可达并见 L3）** | 手机 ping `1.1.1.1` 3/3；TUN `l3_packets +6`、L4 计数不变。产品只提供聚合 L3 计数，没有 ICMP 逐流记录。 |
| IPv6 / 双栈 | **BLOCKED（环境）** | 手机 `wlan0` table 1030 只有 `fe80::/64`，无全局/ULA 前缀；`ping6` 返回 `Network is unreachable`。现有 LAN 不能验证 phone-level IPv6、IPv6-only 或双栈 Gateway。 |
| 非 TCP/UDP 其他协议 | **UNEXECUTED** | 普通 Android 非 root shell 无安全、可控的 raw-IP 注入入口；没有用伪造结果补格。 |
| 字面全流量完整抓取 T15 | **未签收** | 只有 IPv4 TCP/HTTPS/WSS 的应用层记录；其他协议主要是直通/阻断策略与 TUN 聚合。缺少 IPv6 真机路径、应用层记录/最终 outcome 及持久化证明。 |

## 主机控制面与发现

- 当前 main 的 root CI run `52964317326` 在真实网关主体上通过 239 项，但失败 2 项：停止 Gateway 后 PF 被外部 enable reference 持有者期望保持 Enabled，实际被关闭；随后 release 外部 reference rc=1。此问题与手机无关，仍应保持 root CI / T07 未全绿。
- 本轮改用 launchd 服务成功启动；临时 plist 仅增加 `PROXYBOT_DATA_DIR` 以绑定仓库外隔离 profile。服务已卸载，plist 不存在。
- `ws_frames.client_ip=127.0.0.1`、运行态 traffic outcomes/counters 大量 `unknown`、非 80/443 只有聚合计数、同源设备表留下多个 active generation，均限制“全流量可审计”声明。

## 恢复与清理

- Gateway：`gateway stop` 与 `uninstall-service` 成功；`utun9` 不存在，IPv4/IPv6 forwarding 均 0，无 ProxyBot/sing-box 测试进程、无测试端口监听、无 Gateway plist 或 `/tmp/proxybot-gateway` 残留。
- 手机：标准设置 UI 将 3 个既有 ProxyBot Local CA 全部移除，用户 CA 页为 0；`proxybot-*`/`pb-*` 下载证书与 `/data/local/tmp/pb-*` 测试文件删除；WireGuard 包不存在。
- 手机网络：代理 `null`、always-on VPN `null`、IP 设置 DHCP、默认网关 `192.168.3.1`、Wi‑Fi `VALIDATED` 且 `NOT_VPN`；Chrome 直接打开 example.com 成功。
- 本会话未删除其他执行线仍在使用的 `/private/tmp/proxybot-*` 目录，也未修改 Linear、commit 或 push。因此这是一份**本轮 Android 普通路径实测完成报告**，不是全项目 T14/全矩阵 PASS 签收。
