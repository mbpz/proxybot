# MIN-79 — Desktop 0.0.2 Preview 发布与真实升级证据

日期：2026-12-31。结论：**所有者批准的 CI-only unsigned Preview 已发布；
Preview.5 (0.0.1) → 0.0.2 的真实升级、数据保留、清理与安装器回滚门禁通过。**

## 批准、tag 与 CI 发布

- 批准提交：`3cb4e40ea1217b6b7f0e42964a4c9e62abe9788a`。
- annotated tag：`desktop-v0.0.2-preview.1`，peeled commit 为上述提交。
- 发布工作流：Desktop Preview release (unsigned preview)，run `52921276279`。
- 首次发布作业在产品/资产全部校验成功后，创建 GitHub Release 时收到
  GitHub API HTTP 500；仅重跑失败作业后 success。没有本地 build、package、
  tag 替换或资产手写。
- Release：<https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.1>，
  非 draft、prerelease、目标 commit 为批准提交。

## 发布资产只读核验

- tar：`proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz`，29,319,695 B，
  SHA-256 `f41eacd3d8a74607cc97f640a0ba461d3cbc63f167b0e6c96d76c71bc66087cb`；
  GitHub asset digest、随包 `.sha256` 与本地复算一致。
- `release-manifest.json` SHA-256
  `bbae5e5f854428d5c27ce8cfa2bbd0a5390c56292ce70a236ca0c03483f23cdc`；
  tag/version/commit 分别为 `desktop-v0.0.2-preview.1`、`0.0.2`、批准提交。
- 解包后按 manifest 逐文件复算：**437/437** 文件字节数与 SHA-256 全部匹配。
- GUI 与随包 sidecar 均为 Mach-O arm64；GUI `CFBundleShortVersionString=0.0.2`，
  bundle id `com.proxybot.desktop`，`codesign` 为 ad-hoc、无 Team ID。
- sidecar 为 `proxybot 2.2.0`；Windows 状态仅
  `COMPILE_ONLY_NO_PREVIEW_ARTIFACT`，未发布 Windows Preview。
- Release 明确标注 unsigned、非 Developer ID、未公证、未 staple、非 GA。

## Preview.5 → 0.0.2 真实升级

在隔离 applications/profile 目录用官方 `d6j-preview-install.py`：

1. 安装官方 Preview.5，返回 `action=installed`、version `0.0.1`。
2. 启动旧 bundle 建立真实 profile，正常自动退出；状态为 stopped，
   `quit_cleanup_count=1`、任务停止、bridge 关闭。
3. 用官方 0.0.2 资产执行 `--allow-upgrade`，返回
   `action=upgraded`、`existingVersion=0.0.1`、`version=0.0.2`。
4. 安装后 profile 中 `ca.pem`、`ca.key`、`history.sqlite` 与用户 sentinel
   的 SHA-256 与升级前逐项一致。
5. 用升级后的 0.0.2 bundle 启动同一 profile 并正常自动退出；上述四项哈希
   仍与升级前完全一致。bundle version 为 `0.0.2`，状态再次记录正常 quit cleanup、
   任务停止与 bridge 关闭。

## 官方安装/LaunchServices/回滚门禁

最终使用修正后的只读 gate，显式绑定 `--commit 3cb4e40…`，结果为：

```text
D6J_PREVIEW_INSTALL_VERIFY: PASS
version=0.0.2 tag=desktop-v0.0.2-preview.1 commit=3cb4e40… archive_sha256=f41eacd3…87cb
launch_services=true uninstall_preserved_profile=true rollback=true negatives=passed artifact_mode=readonly
```

- LaunchServices 正常窗口 5 帧，自动退出后 `quit_cleanup_count=1`、tasks stopped、
  bridge closed、profile lock 与请求端口释放。
- 卸载只移除临时应用目录中的 bundle，保留 profile/CA/history。
- 负例包括 checksum、tag/version、非法覆盖、symlink、错误 bundle identity 等。
- `renameFailure` 与 post-swap `verificationFailure` 都恢复旧 bundle 且无隐藏残留。
- 证据 MANIFEST 全量校验通过，宿主路径/凭据模式泄漏扫描为 0。
- 证据目录：`/private/tmp/proxybot-min79-upgrade-20261231/gate-002-current`。

gate 原先把完整 `DYLD_PRINT_ENV` 输出写入证据导致宿主路径泄漏自停；修正分支
仅在内存中证明隔离环境键存在，原始输出立即删除，不进入证据，不放宽 leak scanner
或启动/回滚检查。回归 19/19 通过；工具修正由 PR #71 承载。

## 非声明

该 Preview 仍不是稳定版、Developer ID 签名版、公证版或 Gatekeeper 认证版；
没有 Windows runtime、干净外部 Mac 或实体设备宣称。这里完成的是 MIN-79 的
严格更高版本发布、真实升级、数据保留、清理与回滚门禁。
