# MIN-92：共享 CA 在 Xiaomi 9 上完成三端共用验证

日期：2026-12-31。执行：DeepSeek Harness D1；设备：Xiaomi 9（`f1a524f0`，Android 11 / MIUI 12.5.6）；监督：Codex。

## 结论

机主手动安装简名证书 `pb-shared.crt` 后，用户凭据中出现的新 ProxyBot Local CA 与共享 profile 的公开 CA 一致：serial `1A36A5A545E782B6D9CF4E0F92FD37CF2564BAEC`，X.509 SHA-256 指纹 `59:C9:FD:53:4D:0F:53:FE:45:37:C8:97:94:D9:85:80:25:F1:A4:66:7B:65:23:A8:56:A5:65:8C:AC:8B:96:35`，公开 `ca.pem` 字节 SHA-256 `5742dd97be46d71593e62de7be993fe0a9dbf37a77f004d314919932511db73a`。旧 Lite CA 未修改。

最终代码等价 main `6b66f95` 的 CI-only Minimal（run `52941920392` / artifact `18320403570`）与 Desktop trial（run `52941921018` / artifact `18320221661`）在同一个 shared profile 上完成 Lite → Desktop → Lite。受信任 HTTPS 与 WSS 在四阶段均通过；切换期间 CA 指纹、公开证书、私钥哈希和规则哈希不变，历史保留，手机无需重装 CA。结束时手机恢复代理=无、DHCP、WIFI VALIDATED、全局代理 null，临时 profile/私钥/原始数据库均已删除。

该证据在 Linear 中关闭了 MIN-92，并补齐 MIN-68 的普通显式代理、受信任 HTTPS/WSS 与恢复行。它不证明透明 Gateway、全流量抓包或最终 T14 清理；MIN-68/77/78 的 Gateway 手机行仍受本机管理员上下文阻塞。

## 可审计材料

- [完整报告](evidence/min92/2026-12-31-shared-trusted/REPORT.md)
- [SHA-256 MANIFEST](evidence/min92/2026-12-31-shared-trusted/MANIFEST.sha256)
- [脱敏证据目录](evidence/min92/2026-12-31-shared-trusted/evidence/)

MANIFEST 覆盖 112 个文件（含报告、公开证书、脱敏数据库摘录和 UI 截图）；其中不含 `ca.key`、原始 SQLite、PIN、cookie、账号正文或私有密钥。
