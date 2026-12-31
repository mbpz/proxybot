# T08 / MIN-79 复核：Preview 版本可用性与 d6j 安装门禁只读/正常窗口协议修复

- 日期：2026-12-31（Asia/Shanghai）
- 执行会话：D3（监督者：Codex）；不接触手机/ADB，不触碰其他会话进程或真实 profile
- main 基线：`7e74494`（Merge PR #53 `feat/t02-readonly-gates`）
- 分支/worktree：`fix/t08-install-gate-readonly-window`（`.agents/worktrees/dsh-5cdee17b-dc59`）
- 政策：CI-only。本轮未运行 `cargo build --release`、`desktop_release_package.py package`、Desktop preview/packaging/tarball/ZIP 脚本、任何本地打包或 App 启动；只读取 GitHub releases/tags/runs 和本地源码，只运行合成 fixture 单测。

## 1. 严格更高版本官方 CI 工件复核（只读）

使用当前 `main@7e74494` 与 GitHub 当前状态核对：

- `gh release list --repo mbpz/proxybot --limit 50`：Desktop Preview 仅 `desktop-v0.0.1-preview.5`、`.4`、`.3`、`.2`；全部 prerelease，最新为 preview.5（published 2026-12-29T14:22:25Z）。`gh api repos/mbpz/proxybot/releases --paginate` 中所有 `desktop-*` 均为 `0.0.1` 版本标签。
- `git ls-remote --tags origin 'desktop-*'`：仅 `desktop-v0.0.1-preview.1..5`，无 `desktop-v0.0.2-*` 或 `preview.6+` tag。
- `desktop/Cargo.toml` 当前 `version = "0.0.1"`；`desktop-v0.0.1-preview.5` 的 release assets digest 与既有 T08 报告一致（tar `c2e35bcd…`）。
- 最新 Desktop workflow runs：`52901869420`（Desktop trial build，main@7e74494，success）只产出短生命周期 `desktop-trial-macos-arm64`（CI-only trial GUI binary，不发布 Release，版本同为 0.0.1）；`desktop-preview-release.yml` 自 preview.5 后无新 tag push run。
- 结论：**没有严格更高版本的官方 CI Desktop Preview 工件**。不伪造第二版本、不本地改 `Info.plist` 造升级包。严格升级仍为 **BLOCKED / UNEXECUTED**；既有 Preview.4→Preview.5 `--allow-upgrade` 返回 `action=repaired`（同版本修复，不计为 `upgraded`）的结论不变。

## 2. T02 只读 gate 与正常窗口自动退出协议审计

- PR #53 已合入 `main@7e74494`：
  - 新增共享只读模块 `desktop/scripts/desktop_gate_artifact.py`；
  - `min53-gateway-sidecar-gate.py`、`min55-wg-profile-gate.py`、`min65-ca-page-gate.py` 支持 `--artifact-dir` / `--artifact-tar`，与旧打包参数互斥；
  - `desktop/scripts/test_desktop_gate_artifact.py` 纳入 `.github/scripts/test-desktop-release-contract.sh`。
- 缺口：T08 使用的官方安装门禁 `desktop/scripts/d6j-preview-install-gate.py` 未合入上述模式：
  - `main()` 仍强制 `--binary` 并调用 `desktop_release_inventory.py` + `desktop_release_package.py package/verify`，不符合 CI-only；
  - LaunchServices 段仍使用 `--args --snap/--tree --size ... --settle`，且未设置 `HOME`/`TMPDIR`/`PB2_SPIKE_EXIT_AFTER_MS`，没有正常窗口自动退出的隔离环境预检；
  - 这正是既有 T08 报告 §7“官方 gate 适配”剩余项。

## 3. 本轮最小修复

仅修改/新增以下文件（不改产品 runtime、版本、workflow、release 资产、Linear）：

1. `desktop/scripts/d6j-preview-install-gate.py`
   - 新增 `--artifact-dir` / `--artifact-tar`（与 `--binary`/`--gateway-host-program` 互斥；只读模式要求显式 `--tag`、`--version`）；只读模式调用共享 `prepare_readonly_artifact()` 校验 tag/commit/version/manifest、tar/.sha256、全部 manifest 文件哈希、GUI/sidecar arm64，并只解包到临时 work；记录 `artifactMode=readonly-external`、`inventory/package/packageVerify=NOT CALLED`。旧打包模式语义保留（仅用于显式旧入口）。
   - LaunchServices 改为**正常窗口 env 自动退出协议**：`PB2_SPIKE_STATUS_FILE` + `PB2_SPIKE_EXIT_AFTER_MS`（默认 20000ms，可用 `D6J_LAUNCH_EXIT_MS` 覆盖且下限 5000ms）；显式隔离 `HOME`/`TMPDIR`/`PB2_DATA_DIR`/`PROXYBOT_DATA_DIR`/loopback 随机端口等 14 个 env；**不再传 `--args --snap/--tree`**。
   - 正常窗口启动前执行 `open -W -n ... --args --help` + `DYLD_PRINT_ENV=1` preflight，逐项断言 14 个隔离 env 实际进入 App 且隔离 profile 未被预检触碰；若 env 未传入（例如沙箱内 `open --env` 失效），**直接拒绝正常窗口启动，不回退默认 profile/端口**，避免重复早期隔离偏差。
   - 运行后校验状态文件（`backend=proxybot-engine`、`phase=stopped`、`route=traffic`、bridge/quit 清理、`frames>=1`、窗口尺寸、`auto_exit_ms` 与请求一致）、临时 profile 锁与请求端口释放、安装树哈希不变；若超时/遗留进程，仅按临时安装 App 精确路径清理并显式报错。
2. `desktop/scripts/test_desktop_gate_artifact.py`
   - 新增 5 项单测：d6j 只读模式首外部命令为 `d6j-preview-install.py verify` 且无 package/inventory；旧模式仍进入 inventory 路径；模式互斥/缺失参数校验；正常窗口 env/命令构造器（无 `--args`/`--snap`/`--tree`，完整隔离 env，`--help` 仅用于 preflight）；源码不含旧 Rune launch 参数。
3. 本状态文档。

## 4. 本轮命令与测试（均不本地打包/不启动 App）

```bash
PYTHONDONTWRITEBYTECODE=1 python3.12 -I desktop/scripts/test_desktop_gate_artifact.py -v
# Ran 17 tests ... OK (rc=0)
python3.12 -m py_compile desktop/scripts/d6j-preview-install-gate.py desktop/scripts/test_desktop_gate_artifact.py
# OK
git diff --check
# OK
```

未运行：`desktop_release_package.py package`、`desktop_release_inventory.py`、cargo release build、任何 App/tarball/ZIP 生成、LaunchServices 启动、`--build` gate、`d6j-preview-install-gate.py` 真实运行（本会话无安全的非沙箱隔离启动上下文；代码级协议+单测已验证）。

## 5. 精确状态分类

- **仍有 PASS 依据（沿用既有 T08 报告与 CI 状态）：** preview.5 官方 unsigned arm64 工件/manifest/全文件哈希/许可 policy 核验；隔离 fresh install/repair/负例/卸载；监督补充后的严格隔离 LaunchServices 再验证（§9）；T02 只读模式已合入且 main 的 contract workflow 曾成功。
- **BLOCKED / UNEXECUTED：** 严格更新版本升级（无更高版本官方 CI 工件）；升级后数据保留与失败回滚；本轮修复后的 `d6j-preview-install-gate.py --artifact-dir` 对 preview.5 的真实端到端运行（仅完成代码与轻量单测，待有权限上下文/CI 执行）；Developer ID/hardened runtime/notarization/Gatekeeper 通过；LaunchServices 窗口像素截图（TCC）；物理手机/WireGuard/TUN/pf 等。
- **本轮未改：** 产品版本 `0.0.1`、tag、workflow、Release、Linear 状态、`desktop/scripts/d6j-preview-install.py` 安装器行为。

## 6. 严格升级阻塞的最小解除路径（需产品发布决策/用户批准）

必须由有发布权限的角色完成发布动作，不能在执行会话里伪造：

1. 产品发布决策：将 `desktop/Cargo.toml` 版本提升到严格大于 `0.0.1`（例如 `0.0.2`），合并到受保护分支并打 tag `desktop-v0.0.2-preview.1`（或更高 preview）；这是产品版本决策，需用户/发布负责人批准，不能由 T08 执行会话修改或本地改 `Info.plist` 代替。
2. 推送该 tag 触发 `.github/workflows/desktop-preview-release.yml`，由 GitHub Actions 完成 inventory→package→verify→publish，生成官方 unsigned arm64 Preview prerelease（含 tar、`.sha256`、manifest、RELEASE-STATUS 等资产）。
3. T08 只读下载该新 release 全部资产，核对 GitHub asset digest；用新门禁 `--artifact-dir <下載目录> --tag desktop-v0.0.2-preview.1 --version 0.0.2`（或 `--artifact-tar`）运行：先安装 preview.5（0.0.1），再用新工件 `--allow-upgrade` 验证 `action=upgraded`、隔离 profile 数据保留、故障注入回滚，并在严格隔离上下文（`--help`+`DYLD_PRINT_ENV` preflight 通过的非沙箱/CI macOS 环境）运行正常窗口自动退出启动验证。
4. 若还需 Gatekeeper/真实窗口像素验收：在有授权屏幕录制/受控干净 macOS 环境执行，不绕过 TCC。

在步骤 1-2 完成前，T08 严格升级保持 **BLOCKED / UNEXECUTED**，不得以 `0.0.1` 的 Preview 编号递增或同版本 `repaired` 冒充升级。
