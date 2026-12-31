# MIN-68 / Xiaomi 9 Lite 显式代理、受信任 HTTPS 与 WSS（2026-12-31）

结论：**Xiaomi 9 + 已发布 Lite `minimal-v2.2.0` 的普通用户显式代理主链路通过。**
与 Desktop Preview 5 报告合并后，普通显式代理的两应用矩阵已有同一 Xiaomi 9 真机证据。

## 工件与设备

- Xiaomi 9 `cepheus`，serial `f1a524f0`，Android 11，Chrome；手机 IP `192.168.3.235`。
- 主机 LAN `192.168.3.207`；使用 GitHub Release `minimal-v2.2.0` 的
  `proxybot-min-aarch64-apple-darwin.tar.gz`，SHA-256
  `7629fd2b6411d079cacb9c38063e276f1e4054920e2bcdf4d4b11963db1d86da`，与 Release
  asset digest 和随包 `.sha256` 一致；`proxybot --version` 为 `2.2.0`。
- Lite 隔离数据目录 `/private/tmp/proxybot-mi9-lite-20261231/profile2`，代理 `18388`、
  透明入口 `18389`、公开 CA 页 `18390`、Web/API `18391`。未使用正式用户 profile。
- 原始脱敏证据：`/private/tmp/proxybot-mi9-lite-20261231/evidence/`。

## 独立 Lite CA 与用户协助

1. 做 Lite 前先移除手机上的 Desktop Preview 5 用户 CA，确认“用户”列表为空。
2. Chrome 打开 Lite 的 `http://192.168.3.207:18390/` 并下载证书；系统提示同名文件时保存为
   `proxybot-ca (1).crt`（660 B）。手机文件 SHA-256
   `a7836bc01c787de74fd0d7ec10967e4bb6b3ec71ff6fe2337be977774965a20f` 与 Lite 公开 CA 一致。
3. 标准设置路径进入 CA 安装；系统 PIN 由用户本人在手机上输入；用户在 DocumentsUI
   选择 15:01 的 `proxybot-ca (1).crt`。
4. “信任的凭据 → 用户”只显示 `ProxyBot Local CA`；证书详情序列号
   `6D:69:21:D4:36:E1:2C:32:09:16:E9:8D:6B:07:C1:C2:74:6E:7C:38`
   与 Lite 公开证书一致，不是先前 Desktop CA。

## 显式代理与受信任 HTTPS

标准 Wi-Fi 详情保持 DHCP，手动代理设为 `192.168.3.207:18388`。Chrome 打开：

`https://example.com/?proxybot_mi9_lite_trusted=20261231`

页面正常显示，无证书警告。Lite 隔离 SQLite 记录：

- `client_ip=peer_ip=192.168.3.235`，`source_type=local_proxy`；
- `scheme=https`，host `example.com`，path `/?proxybot_mi9_lite_trusted=20261231`；
- status `200`，完整响应 577 B，`resp_truncated=0`，error 为空。

## WSS

Chrome 打开本地固定测试页并连接公网 `wss://ws.postman-echo.com/raw`。页面显示
`OPEN` 与 `ECHO:proxybot-mi9-wss-20261231`。Lite SQLite `ws_frames` 记录：

- host `ws.postman-echo.com`、client `192.168.3.235`；
- `c2s` 与 `s2c` 两个 opcode 1、UTF-8、25 B、未截断帧；
- payload 为固定测试字符串，与浏览器回显一致。

## 物理相机 QR 实扫

Lite 使用同一已安装 CA 的隔离 profile 重新监听 `18390`。主机从
`/api/qr.svg` 生成二维码并离线解码为 `http://192.168.3.207:18390/`，仅将该解码
结果作为自动交叉检查。用户随后用 Xiaomi 9 系统相机物理扫描主机屏幕上的二维码；
手机自动选择 MIUI 浏览器，打开并显示标题 **ProxyBot device setup**，地址为
`192.168.3.207:18390/`。该结果不是主机自解码冒充，也不是在手机地址栏手工输入 URL。

## 恢复

- 标准 Wi-Fi 详情把代理改回“无”，保存后 `settings get global http_proxy` 为 `null`，
  IP 保持 DHCP，网关/DNS 未改。
- 强制停止 Chrome 后重新打开带新查询串的 `https://example.com/`，页面正常显示。
- 恢复前后 Lite 数据库计数稳定为 `requests=16`、`ws_frames=5`，证明直连页面没有
  继续进入 ProxyBot。
- 验证结束后保留 Lite 用户 CA 供后续 Gateway 验收继续使用；最终 T14 必须移除手机下载的
  `proxybot-ca.crt`、`proxybot-ca (1).crt` 与用户 CA，再检查宿主/手机恢复和敏感临时数据清理。

## 仍待完成

- 本报告只闭环普通显式代理行，不证明 Gateway、透明旁路由、WireGuard 或全流量覆盖。
