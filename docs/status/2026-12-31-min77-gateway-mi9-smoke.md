# MIN-77 / T06 真机最小闭环：Xiaomi 9 → 产品自启 PF → 生产 TUN/sing-box → 透明捕获 → 恢复（2026-12-31/2027-01-01）

**结论（建议）：MIN-77 / T06 的最小闭环真机证据已取得，建议 Done。** 在真实 Xiaomi 9（`f1a524f0`）上，使用 GitHub Actions CI trial 工件在隔离 profile 启动产品 `gateway start`，由产品自身启用 PF 并建立生产 TUN/sing-box；手机以标准 Wi‑Fi 静态设置（无代理、无 VPN）经 Gateway 产生 HTTP/HTTPS/WSS 流量，进入隔离 `history.sqlite` 与 `flow_evidence`。其中 **Chrome HTTPS 请求**的来源身份为 `gateway`、`client_ip=192.168.3.235`、`identity_source=tun_source_ip`、`confidence=inferred`；**MIUI 系统浏览器纯 HTTP** 为 `gateway` 但 `client_ip=NULL`/`unknown`，**WSS 帧**的 `client_ip=127.0.0.1` 是 handoff 对端而非手机身份（详见 §3 已知身份缺口，不能把摘要单独引用为全部流量都有手机身份）。随后由机主执行产品 `gateway stop`，PF 回到 Disabled、生产 anchor 清空、`utun7` 移除、系统原 `utun6` 保留、forwarding 0/0，手机恢复 DHCP/代理无/VPN 关并删除本轮用户 CA 与下载物。**本报告不是 MIN-85/T14 最终签收，也不关闭 MIN-86/T15：** M1 的路由 outcome 真值、DNS/QUIC/其他协议完整证据、真实 IPv6 LAN/手机 IPv6、条件明文/pinning 分类与逐类真机矩阵仍未完成。

## 1. 工件与运行环境

- 工件：GitHub Actions 手工 trial run `52969319604`（`trial-minimal-arm64`），commit `618f5008caec706686877d935efc3254b81c5663`（含 PR #90 PF token 修复；不含 PR #91 逐类计数）。tar SHA-256 `eaebd684ce2e77082b4f97fc67ff969e64a8322cd99f6e810c5942d948de2cc4`；解包二进制 `proxybot 2.2.0`，SHA-256 `d42531adf4f992396b66265af5c78d622ddbeb168df595ef867956b612503621`。未本地 release build/package。
- 主机：macOS arm64，LAN `en1 = 192.168.3.207/24`；测试前已存在系统 `utun0…utun6`。产品默认固定 `utun6` 导致首次启动 `sing-box FATAL configure tun interface: Connect: resource busy`；本轮按机主/监督指示改用空闲 `--tun utun7`，并仅清理失败尝试遗留写在既有 `utun6` 上的 ProxyBot 专属地址（不销毁系统 `utun6`）。**这是已复现的产品默认 TUN 选择缺陷，另由产品修复 PR 处理；本轮真机证据使用显式空闲 tun。**
- 外部未修改 GPL-3.0 `sing-box 1.14.4`：`/opt/homebrew/bin/sing-box`。
- 隔离 profile：`/private/tmp/proxybot-min77-run-20261231/profile`（测试后删除）；Lite 监听默认端口 8088/8089/8090/8899，CA 页 `http://192.168.3.207:8090/`；本轮 CA 指纹 `fe85d59aacd799f0cfe80f8ffcd56ead07f0d57e7acdc471126048e7ee89418a`（公开证书 SHA-256，见 [ca-public-sha256.txt](evidence/min77-gateway-20261231/ca-public-sha256.txt)）。

## 2. 真机结果

| 面 | 结果 | 证据 |
| --- | --- | --- |
| 产品 Gateway 真实运行 | **PASS** | `gateway: running`，实例 `1798747605891-84054`，supervisor `84271`、sing-box `84505`；health `tun=up (10.255.0.1) child=alive pf=active proxy=ok`；state `pf_active=true`、`tun=utun7`、`iface=en1`、`cidr=192.168.3.0/24`、`ipv6_tun_active=true`（LAN 无 IPv6 前缀，`ipv6_routing_active=false`、`cidr6=""`）。[gateway-status.txt](evidence/min77-gateway-20261231/gateway-status.txt)、[gateway-state-sanitized.json](evidence/min77-gateway-20261231/gateway-state-sanitized.json) |
| 产品自启 PF 与实际 anchor | **PASS** | 停止前 `PF Status: Enabled for 0 days 00:06:16`，`com.apple/proxybot-tun` 存在 IPv4 `pass`/`route-to (utun7 10.255.0.2)` 规则，`forwarding4=1 forwarding6=0`；非手动 `pfctl -E`。[gateway-stop-recovery.txt](evidence/min77-gateway-20261231/gateway-stop-recovery.txt) |
| 透明 HTTP | **PASS（含已知身份缺口）** | MIUI 浏览器 `neverssl.com` 纯 HTTP `requests` id7 `GET /?gateway_min77_miui_http=1` 200、resp_len 6365、`source_type=gateway`、`scheme=http`；id8 301、id9 200（`relaxedyoungfreshsunrise.neverssl.com`）。系统浏览器 HTTP adapter 未回填 `client_ip`（NULL，`identity_source=unknown`、`confidence=unknown`），见 §3 已知边界。 |
| 透明 HTTPS 与身份 | **PASS** | Chrome `example.com` id2 `GET /?gateway_min77_http=1` 200、resp_len 577、`scheme=https`；`neverssl.com` id3 `GET /?gateway_min77_plain_http=1` 200、resp_len 6365（Chrome 将 HTTP 输入升级为 HTTPS）；两者均 `source_type=gateway`、`client_ip=192.168.3.235`、`identity_source=tun_source_ip`、`confidence=inferred`。[requests-sanitized.txt](evidence/min77-gateway-20261231/requests-sanitized.txt) |
| 透明 WSS | **PASS（帧级；归属列有缺口）** | Chrome 受控本地探针页建立 `wss://echo.websocket.org`；`tls_attempts` id220 `echo.websocket.org` `passthrough=0`；`ws_frames` 3 帧：id1 s2c 32B `Request served by 4d896d95b55478`、id2 c2s 18B `proxybot-min77-wss`、id3 s2c 18B 回显，均 UTF-8/opcode 1/truncated 0；页面显示 OPEN 与回显。`ws_frames.client_ip=127.0.0.1` 是 handoff 对端而非手机身份，见 §3。[ws-frames-sanitized.txt](evidence/min77-gateway-20261231/ws-frames-sanitized.txt)、[tls-summary.txt](evidence/min77-gateway-20261231/tls-summary.txt) |
| TUN 观测聚合增长 | **PASS（聚合，无端点/payload）** | `flow_evidence` 保持 `freshness=live`，`records=0`、`capture_error=None`；L3/L4 计数从早期 live `l3_packets=129/l3_bytes=40753/l4_flows=15` 增长到停止时冻结 `l3_packets=3904/l3_bytes=819535/l4_flows=498/l4_packets=3898/l4_bytes=818979`。该工件 commit `618f500` 早于 PR #91，无 `per_class` 字段。 |
| 手机设置与恢复 | **PASS** | 测试时：静态 IP `192.168.3.235/24`、网关 `192.168.3.207`、DNS `192.168.3.1`、代理 NONE、VPN 关。恢复后：`IP assignment: DHCP`、`Proxy settings: NONE`、`validatedInternetAccess trusted`、`http_proxy=null`、`always_on_vpn_app=null`；机主在标准 UI 删除唯一本轮 `ProxyBot Local CA`（用户列表空）并删除 `/sdcard/Download/proxybot-ca.crt`；Chrome 直连 `https://example.com/?post_restore_min77=1` 成功。之后机主/监督执行正常重启（`sys.boot_completed=1`），重启后 DHCP/NONE/validated 保持，旧保存配置中的 HTTP proxy 缓存字段不再出现。[phone-and-host-before-restore.txt](evidence/min77-gateway-20261231/phone-and-host-before-restore.txt)、[phone-after-restore.txt](evidence/min77-gateway-20261231/phone-after-restore.txt) |
| 产品停止与网络恢复 | **PASS** | 产品 `gateway stop` 输出 `gateway stopped (recovery: success)`；停止后 `gateway: stopped`、health `tun=absent(no-ipv4) child=missing pf=inactive proxy=ok`、`PF Status: Disabled`、生产 anchor 无规则、`utun7=removed`、`utun6=present`（系统原有）、`forwarding4=0 forwarding6=0`、无 supervisor/sing-box 残留进程。[gateway-stop-recovery.txt](evidence/min77-gateway-20261231/gateway-stop-recovery.txt) |

数据库计数（测试结束时）：`requests=9`、`tls_attempts=226`、`ws_frames=3`（[db-counts.txt](evidence/min77-gateway-20261231/db-counts.txt)）。后台 MIUI 应用大量 TLS 握手因用户 CA 不被系统应用信任而返回 `CertificateUnknown`，属已知边界；受控 Chrome HTTPS/WSS 成功捕获，未绕过证书警告或 pinning。

## 3. 已知边界（不得写成 PASS 或不存在）

- **WSS 帧归属缺口：** `ws_frames.client_ip` 记录为 handoff 对端 `127.0.0.1`，未回填手机来源；TTL/DB 中 `tls_attempts` 同列亦为 `127.0.0.1`。来源声明应依据同会话 `requests`/TLS 可信度与 gateway 路径，不能声称帧级手机 IP 归属。后续产品修复项。
- **系统浏览器 HTTP 身份缺口：** 经系统 HTTP adapter 的纯 HTTP 请求（id7/8/9）`client_ip` 为空、`identity_source=unknown`；Chrome 的 TUN 路径 HTTPS（id2/3）则可映射到 `192.168.3.235`/`tun_source_ip`/`inferred`。
- **默认 TUN 选择缺陷：** 真实主机已有系统 `utun6`，产品默认固定 `utun6` 且启动前只检查存在性，导致 sing-box `resource busy` 并可能写入已有接口地址。本轮以显式空闲 `utun7` 完成真机验证；产品修复（自动选择空闲 utun、拒绝复用已有接口、启动前校验）必须合入并由 root CI 验证后才能关闭该缺陷，不能用本轮临时脚本覆盖为已修复。
- **MIUI 保存配置缓存字段：** 恢复后、正常重启前，`dumpsys wifi` 的既有保存网络对象曾打印旧的 `HTTP proxy: [192.168.3.207] 18788` 字段，而有效设置已为 `Proxy settings: NONE`、`http_proxy=null`、DHCP、Wi‑Fi validated、Chrome 直连成功。机主/监督已执行正常重启，重启后该缓存字段不再出现，有效状态保持 DHCP/NONE/validated；机主最终 attestation 仍需确认恢复后正常上网与清理事实。
- **IPv6 / 全流量：** 主机 LAN 无可用 IPv6 前缀（`cidr6=""`），仅 `ipv6_tun_active=true`；真实手机 IPv6/双栈、DNS/QUIC/非 80/443 完整观测、forwarded/relayed/dropped 真值与条件明文/pinning 分类均属 MIN-86/T15 未完成项。
- **逐类计数：** 本工件 commit `618f500` 不含 PR #91 `per_class`；逐类 root 证据已由 PR #91/root run `52968324435` 提供，真机逐类矩阵仍待 MIN-86。

## 4. 清理与 T14/MIN-85 状态

- 本轮测试进程：产品 `gateway stop` 已完成（见上）；隔离 Lite 已停止；仅本轮隔离 profile（含 `ca.key`、`history.sqlite`、handoff key/临时 config）与 CI 临时解包目录已删除；仓库内证据仅保留脱敏文本与公开值，不含私钥、原始敏感流量或用户数据。
- **MIN-85 / T14 仍 BLOCKED，未签收：** 机主 attestation、正式 profile 基线外 `quic-policy` 处置、最终 root 完整 `t14_final_gate.py` 门禁尚未完成；非 root 只读预检不能替代。记录见 [2026-12-31-min71-closeout-ledger.md](2026-12-31-min71-closeout-ledger.md) 与后续 T14 报告。
- 本报告未修改 Linear；建议由监督层复核后更新 MIN-77/T06 状态。MIN-86/T15 仍 In Progress，MIN-71 总纲保持 In Progress。

## 5. 脱敏证据 MANIFEST

`docs/status/evidence/min77-gateway-20261231/MANIFEST.sha256` 覆盖本目录全部 12 个证据文件；校验命令：`cd docs/status/evidence/min77-gateway-20261231 && shasum -a 256 -c MANIFEST.sha256`。
