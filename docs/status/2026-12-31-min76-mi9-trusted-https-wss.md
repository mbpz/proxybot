# MIN-76 / Xiaomi 9 受信任 HTTPS 与 WSS 真机证据（2026-12-31）

结论：**Xiaomi 9 + Desktop Preview 5 的普通用户显式代理主链路通过。**
机主 PIN 由用户本人在手机上输入；本文不保存 PIN、私钥或原始敏感抓包。

## 输入与设备

- 手机：Xiaomi 9，`cepheus`，serial `f1a524f0`，Android 11，Chrome 已安装。
- 主机 LAN：`192.168.3.207`；手机：`192.168.3.235`，同一 Wi-Fi。
- 工件：已发布的 `desktop-v0.0.1-preview.5` 解包二进制，GUI SHA-256
  `2924872b431d5a78c4dabe86239bee82d60b92dd03d62db72ec8902b4a0bfae5`。
- 隔离运行：临时 profile，代理 `18188`、透明入口 `18189`、公开 CA 页面 `18190`；
  未使用正式 `/Applications/ProxyBot.app` 或正式用户 profile。
- 原始脱敏证据：`/private/tmp/proxybot-mi9-full-20261231/evidence/`。

## CA 下载与人工 PIN

1. Chrome 打开 `http://192.168.3.207:18190/`，页面标题为“ProxyBot 公开 CA 证书”。
2. Chrome 对 HTTP 证书下载显示“不安全下载”，选择保留；手机保存的
   `proxybot-ca.crt` 为 660 B，SHA-256
   `dd1016bad7291cdedf16952f76c80fc0c8d8a5651996217365fb53f1470d9a42`，
   与主机公开 `ca.crt` 字节一致。
3. 标准设置路径进入“加密与凭据 → 安装证书 → CA 证书”。系统显示 CA 风险警告后，
   进入设备凭据确认。该 PIN 由用户在手机上亲手输入，未发送到聊天或写入证据。
4. 解锁后 DocumentsUI 选中 660 B 的 `proxybot-ca.crt`。设置返回后，
   “信任的凭据 → 用户”显示 `ProxyBot Local CA`。

## 显式代理与受信任 HTTPS

在标准 Wi-Fi 网络详情中保持 IP 设置 DHCP，将代理设为手动：
`192.168.3.207:18188`。Chrome 打开：

`https://example.com/?proxybot_mi9_trusted=20261231`

页面正常显示，无证书警告。Desktop 隔离 `history.sqlite` 记录：

| client/peer IP | scheme | host/path | status | 响应 |
| --- | --- | --- | ---: | --- |
| `192.168.3.235` | https | `example.com/?proxybot_mi9_trusted=20261231` | 200 | 577 B，未截断 |
| `192.168.3.235` | https | `example.com/s.js` | 200 | 1963 B，未截断 |

因此该请求不是仅被代理看到 CONNECT：ProxyBot 已获得解密后的 HTTPS URL、状态码、
来源手机 IP 与完整响应。

## WSS

临时本地页面只包含固定测试字符串 `proxybot-mi9-wss-20261231`，Chrome 通过系统代理
连接公网 `wss://ws.postman-echo.com/raw`。页面显示 `OPEN` 和
`ECHO:proxybot-mi9-wss-20261231`。ProxyBot `ws_frames` 记录：

- host `ws.postman-echo.com`，client `192.168.3.235`；
- `c2s` 与 `s2c` 两个 opcode 1、UTF-8、25 B、未截断的帧；
- payload 均为固定测试字符串，已由页面回显交叉验证。

## 恢复与清理

- 在标准 Wi-Fi 详情把代理改回“无”，保存后 `settings get global http_proxy` 为 `null`，
  IP 保持 DHCP，网关/DNS 未改。
- 停止 Chrome 后重新打开带新查询串的 `https://example.com/`，页面正常显示。
- 恢复前后 Desktop 数据库计数保持：`requests=6`、`ws_frames=5`，证明直接浏览没有
  再经过 ProxyBot；代理缓存未导致持续转发。
- 验证结束时保留用户 CA 供后续 MIN-68/MIN-77/MIN-86 的 Xiaomi 9 验收继续使用；
  最终 T14 阶段必须删除手机下载文件并按产品流程卸载该用户 CA。

## 边界

- 本报告闭环的是 **Xiaomi 9 + Desktop Preview 5**。Lite CLI 与不同 CA/profile 的矩阵仍待执行，
  QR 物理相机实扫也仍需人工把手机对准主机屏幕；不以主机解码二维码冒充实扫。
- 本报告不证明 Gateway、透明旁路由、WireGuard 或全流量 L3/L4 覆盖；这些分别由
  MIN-77、MIN-78 与 MIN-86 继续验收。
