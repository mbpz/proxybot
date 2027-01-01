# T14 共享存储残留复核与门禁补洞（2027-01-01）

结论：最终门禁原先只检查 `/sdcard/Download`，漏掉了共享存储根目录中的 4 个
`proxybot-*.xml` 测试工件。它们已在 Xiaomi 9 `f1a524f0` 上按精确路径删除，门禁已补上共享存储扫描；
MIN-85 / T14 仍保持 In Progress，剩余 blocker 是机主 attestation 与需要 sudo 密码的 root 完整门禁，
本报告不构成签收。

## 发现与处置

- 基线：`main@35c0df0`，Xiaomi 9 `f1a524f0`，Android 11 / MIUI，机主确认已解锁。
- ARTEMIS 诊断：设备在线、解锁、截图 probe 通过；自主任务因运行环境缺少多模态 LLM key 无法启动。
  本项使用只读 ADB/UIAutomator 导航与 `screencap` 完成，未修改手机网络或信任配置。
- 只读文件管理器搜索 `proxybot` 显示 4 项；`adb shell find -L /sdcard` 定位到共享存储根目录，
  均不属于 `/sdcard/Download`：

| 精确路径 | 大小 | mtime |
| --- | ---: | --- |
| `/sdcard/proxybot-mi9-window.xml` | 17,807 B | 2026-12-31 14:51 |
| `/sdcard/proxybot-picker.xml` | 27,729 B | 2026-12-31 14:52 |
| `/sdcard/proxybot-lite-ca.xml` | 26,412 B | 2026-12-31 15:01 |
| `/sdcard/proxybot-lite-cert-detail.xml` | 14,351 B | 2026-12-31 15:03 |

这 4 项按名称、大小、时间和前序真机操作判定为 UI hierarchy/XML 测试工件；未读取或导出其内容。
已仅删除这 4 个精确路径。删除后 `find -L /sdcard -maxdepth 1 -iname 'proxybot*'` 无输出；重启
文件管理器进程并重新搜索 `proxybot`，UI 显示“没有找到相关文件”。脱敏前后截图、Wi-Fi 与浏览器
截图及门禁报告保存在仓库外 `/private/tmp/proxybot-t14-codex-20270101/`，不提交原始手机工件。

## 门禁修复

`scripts/t14-final-gate/t14_final_gate.py` 的 `phone_state` 现在除 `/sdcard/Download` 外，还只读扫描
`/sdcard` 前三层中的 `proxybot*` 与 `pb-*`。扫描失败或找到任一工件都会 fail-closed；证据只记录路径。
README 同步说明扫描范围。新增回归测试覆盖根目录 XML、Download 内证书与 `pb-*` 工件；
`python3 -m unittest discover -s scripts/t14-final-gate -p 'test_*.py'` 共 20 项通过。

当前 main 工作树的真实非 root 复跑（`gate-nonroot-after-phone-cleanup.json`）：

- `phone_state=PASS`，包含 `shared_storage_proxybot_files=[]`；
- `dependencies`、`formal_profile`、`temp_sensitive`、`host_network`、`forwarding`、`profile_lease` 均 PASS；
- 仍为 `BLOCKED`（退出码 2）：4 项只有 root 才能正向验证的进程/监听/PF/launchd 与缺少机主 attestation。

## 尚存 blocker

1. 机主确认并填写仓库外 attestation。历史脱敏截图
   `docs/status/evidence/min92/2026-12-31-shared-trusted/evidence/ui/35-trusted-list.png` 记录了清理前
   2 条 `ProxyBot Local CA`、0 条无关用户 CA；本次标准 UI 实拍确认最终用户 CA 列表为空。不得由
   代理代签 `owner_confirmed=true`。
2. 当前非交互 `sudo -n true` 返回“a password is required”。完整门禁必须由机主在真实终端输入
   sudo 密码运行并取得退出码 0；只有该报告、脱敏截图和 MANIFEST 复核完成后，才能签收 MIN-85 并收口 MIN-71。
