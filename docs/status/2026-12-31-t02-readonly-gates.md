# R14 / T02：min53/min55/min65 只读复用已发布工件模式

- 日期：2026-12-31（Asia/Shanghai）
- 任务：R14（解除 T02 三个 `BLOCKED_POLICY` gate 的工具缺口）
- main 基线：`acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3`
- worktree/分支：`.agents/worktrees/feat-t02-readonly-gates` / `feat/t02-readonly-gates`（基于 main `acb8f2b`，改动未 commit/push，待监督复核）
- 结论：**三个 gate 新增只读消费已发布/外部 CI 工件的合规模式，并对 Preview.5 实际 PASS**；只读模式不调用 `desktop_release_package.py`、不调用 `desktop_release_inventory.py`、不执行 cargo build/打包、不写回输入工件。旧 `--desktop-binary/--gateway-host-program` 打包模式语义保留（契约 fake-tools 回归 PASS=35）。未改 PR #50/#51/#52、未改产品 runtime、未改 workflow/发布版本。

## 变更文件

- 新增 `desktop/scripts/desktop_gate_artifact.py`：共享只读工件校验/解包模块。
- 新增 `desktop/scripts/test_desktop_gate_artifact.py`：12 项单测（合成 fixture + subprocess spy）。
- 修改 `desktop/scripts/min53-gateway-sidecar-gate.py`、`min55-wg-profile-gate.py`、`min65-ca-page-gate.py`：增加只读 artifact 模式，旧模式分支保留。
- 修改 `.github/scripts/test-desktop-release-contract.sh`：把新增 12 项单测纳入现有 contract/fake-tools 回归（无 workflow 改动）。
- 新增本报告。无产品代码、版本、release workflow 或 profile 改动。

## 新 CLI 与模式互斥

三个 gate 均新增：

- `--artifact-dir DIR`：指向**已发布 CI 工件目录**（包含 `<tar>`、`<tar>.sha256`、`release-manifest.json`、`RELEASE-STATUS.txt`）；只读校验并从 tar 解包到临时 work 目录。
- `--artifact-tar TAR`：指向已发布 tar；同目录的 `.sha256`/manifest/RELEASE-STATUS 一并只读校验，tar 只在临时 work 解包。

规则：`--artifact-dir` 与 `--artifact-tar` 必须二选一；它们与旧 `--desktop-binary/--gateway-host-program` **互斥**；不传旧二元参数也不传 artifact 参数时 argparse 报错。旧模式（同时传 `--desktop-binary` 与 `--gateway-host-program`）继续走原有 inventory/package/verify/community-policy 路径，默认 tag/版本/输出语义不变。`min53/min65` 的默认 tag 仍保留 preview.4/preview.6；消费 Preview.5 时显式传 `--tag desktop-v0.0.1-preview.5 --version 0.0.1`。`min55` 仍要求 `--base-commit` 与 `--tested-commit`，只读模式校验 manifest release/source commit 等于 `--tested-commit`。

## 只读校验内容（`desktop_gate_artifact.py`）

- 身份：tag 必须是 `desktop-vX.Y.Z-preview.N`，`--version` 与 tag 版本一致；manifest `release`/`source` 的 tag/commit/version/channel/previewNumber、bundle app/bundleId/executable/version、bundle gatewayHostProgram（kind=`bundled-lite-cli-sidecar`、path、executable、bytes、sha256）、macOS arm64 Preview 映射与 unsigned Preview signing 字段全部校验；`RELEASE-STATUS.txt` 必须含 UNSIGNED PREVIEW/not a stable/GA release 且 tag/version/commit/channel 与期望一致。
- tar/SHA/manifest：校验 `<tar>.sha256`、manifest `archive.sha256/bytes`、tar 实际大小与 SHA-256；解析 tar 仅允许常规文件、无重复、安全相对路径（拒绝绝对路径/`..`/反斜杠/空段），archive 成员集合必须与 manifest `files` 完全一致；要求 LICENSE、THIRD_PARTY_*、RELEASE-STATUS、Info.plist、GUI、sidecar 存在；拒绝 Lite/profile 禁止资产（`proxybot-min`、`minimal/`、`install.sh`、`ca.key`、`history.sqlite`、`peers.json`、`profile.json` 等）。
- GUI/sidecar：解包到隔离临时目录后逐文件校验 manifest 的 bytes/SHA-256（437 项）、Info.plist bundle id/version/executable、GUI 与 sidecar 的 thin 64-bit little-endian arm64 MH_EXECUTE、sidecar tar 模式与解包后可执行位、sidecar bytes/SHA 与 manifest gatewayHostProgram 及 files 记录一致。
- 隔离：`--output-dir` 与 artifact 目录不能相同或互相嵌套；临时 work 目录不能位于 artifact 目录内；helper 不写入 artifact 目录，不调用 subprocess/package/inventory；只读模式仍调用 `desktop_community_release_policy.py verify-artifact` 只读校验社区 notice/policy，并在 record 中明确 `inventory/package/packageVerify = NOT CALLED`。

## 回归测试

- 新增 `desktop/scripts/test_desktop_gate_artifact.py`：**12/12 OK**（普通环境与 `D6H_ALLOW_FAKE_ADHOC=1` 各跑一次）。覆盖：有效 artifact-dir/artifact-tar；错误 commit/tag/version；tar SHA 篡改；manifest 文件哈希篡改；未列 tar 成员与 `../` 越界成员；sidecar 非可执行模式；错误架构；未隔离输出目录；模式互斥/旧模式选择；helper 无 package/inventory/cargo 调用；spy 证明三个 gate 只读路径首个外部命令是 `desktop_community_release_policy.py verify-artifact`、无 `desktop_release_package.py`/`desktop_release_inventory.py`；旧模式仍从 `desktop_release_inventory.py` 进入打包路径。
- `bash .github/scripts/test-desktop-release-contract.sh`：**rc=0，PASS=35**（包含新增 `PASS: T02 gate read-only artifact CLI/verification regression`）；旧 preview 打包/验证/负面篡改/签名预检/工作流语义均回归通过。
- `python3 -m py_compile` 全部改动 Python 脚本通过；`bash -n` 修改的 contract 脚本通过。

## Preview.5 实际只读运行结果

固定输入：`/private/tmp/proxybot-r2-desktop-preview5-2026-12-31`，tar SHA-256 `c2e35bcd0a5453257c7cdbadaba2b1d5a01c036d90342fe5e145be526b8ee5bf`，GUI SHA-256 `2924872b431d5a78c4dabe86239bee82d60b92dd03d62db72ec8902b4a0bfae5`，sidecar SHA-256 `0de9c3fa8c1cbda97eff374f840358ef33f4ada4773fcf98d4fd545cb358f2d3`，tag `desktop-v0.0.1-preview.5`，commit `acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3`，version `0.0.1`。运行后输入 tar 哈希不变。

| gate | 命令模式 | 结果 | 关键证据 |
| --- | --- | --- | --- |
| min53 | `--artifact-dir` | **rc=0 PASS** | `MIN53_GATEWAY_SIDECAR_GATE: PASS ... wireguard_start=true wireguard_stop=true singbox_root_hint=true no_env=true no_fake_adhoc=true manifest_entries=34`；record `artifactMode=readonly-external`，packaging 字段 NOT CALLED；sidecar 与 GUI hash 与 Preview.5 一致 |
| min53 | `--artifact-tar` | **rc=0 PASS** | 同上（验证 tar 输入模式、解包只到临时 work）；`gates/min53-readonly-tar/` |
| min55 | `--artifact-dir` | **rc=0 PASS** | `MIN55_WG_PROFILE_GATE: PASS ... pb2_only=true ui_running=true cross_profile_no_misstop=true dual_env_priority=true default_profile_unchanged=true no_fake_adhoc=true`；record `artifactMode=readonly-external` |
| min65 | `--artifact-dir` | **rc=0 PASS** | `MIN65_CA_PAGE_GATE: PASS default_ca_port=8090 override=true conflict_unavailable=true secret_paths=false port_release=true`；record `artifactMode=readonly-external`；default/override/conflict-8090 三场景均通过 |

以上命令均在一次性 `danger-full-access` 下执行（原因见下），使用临时 profile、随机端口与独立输出目录；recovery 后无残留 ProxyBot App 进程、无 8088/8089/8090 监听。证据记录中的 `archiveSha256` 均为 `c2e35bcd…`、`manifestFileCount=437`、`desktop=2924872b…`、`sidecar=0de9c3fa…`。

## 环境/沙箱限制记录（非产品缺陷）

- DSH 沙箱内 `/usr/bin/open --env` 会丢失临时 `PB2_DATA_DIR`，首次 min65 只读尝试（`OUT/gates/min65-readonly`、`OUT/logs/min65-readonly.log`）因此回退默认真实 profile，在 `profile/ca.pem` 断言处失败；证据保留但**不计为产品 profile/CA.pem 缺陷**。
- 调试期一次手动 LaunchServices/直接二进制测试也未生效 `PB2_DATA_DIR`，更新了默认 profile 的 `history.sqlite-shm` mtime（11:22/11:23）；`ca.pem`、`ca.key`、`history.sqlite`、`rules/`、`profile.lock` 内容/mtime 未变，未复制任何 secret/流量到证据。当前默认 profile 元数据哈希因此不同于 T02 记录（仅 shm mtime）。
- 已终止所有由本次启动的 ProxyBot/open 进程并确认 8088/8089/8090 无监听；随后所有 gate 均在 `danger-full-access` 下以隔离临时 profile 运行并 PASS，默认 `ca.pem` mtime 保持 `Dec 27 21:54:40 2026`。详细记录：`OUT/logs/env-sandbox-note.txt`。

## 对 T02 与 CI 的影响

- **打包策略阻塞已消除（在本 worktree diff 复核/合入后）**：三个 gate 现在可直接只读消费已发布 Preview.5 工件并得到实际 PASS，不再需要本地打包。T02 当前仍保持 **In Progress**：本 diff 待监督复核/合入；PR #52（d5 并行 flake 修复）也待合入；合入后建议按只读模式重跑 min53/min55/min65 并更新 T02 状态。root/TUN/pf/SingBox 真机、物理设备、Developer ID/公证等仍按 issue 归环境 BLOCKED，不写 PASS。
- **CI 兼容建议**：现有 `.github/scripts/test-desktop-release-contract.sh` 已纳入 12 项新单测（contract workflow 已因 `desktop/scripts/**` 路径触发，无需新 workflow）。发布流程仍走原 inventory→package→verify 路径，未被改动；预览 token/commit 校验不变。若未来 CI 作业在打包后对下载的工件运行这些 gate：用 `download-artifact` 得到包含 tar/.sha256/manifest/RELEASE-STATUS 的目录并传 `--artifact-dir`（或传单个 tar 的 `--artifact-tar`），显式传 `--tag/--version/--base-commit`（min55 另传 `--tested-commit`），设置 `PYTHONDONTWRITEBYTECODE=1`；在需要 LaunchServices/临时 profile 的环境要确保 `open --env` 生效（本沙箱需 outer full-access）。

## 证据

`/private/tmp/proxybot-r14-t02-readonly-gates`：`gates/`（min53-readonly、min53-readonly-tar、min55-readonly、min65-readonly-fullaccess；首次沙箱失败的 min65-readonly 也保留）、`logs/`（各 gate 日志、12 项单测日志、contract 日志、env-sandbox-note）、报告副本与 `MANIFEST.sha256`。未 commit/push，diff 保留待监督复核。

## Post-merge 修复（2026-12-31；origin/main 已含 #50/#51/#52）

- 将 `origin/main` 合入本分支后，contract 最初在 `FAIL: valid preview tag rejected` 退出。复现确认**不是** #51 的新 release-metadata 校验与 #53 fixture 字段语义冲突：本机 PATH 将 `python3` 解析为 macOS 系统 Python 3.9（无 `tomllib`），`validate-desktop-release-tag.sh` 的 `import tomllib` 失败，测试在到达 #51 新增负例前退出。以系统 Python 3.9 的 PATH 可稳定复现同一日志；使用 Python 3.12 时 #51 的 manifest release.version/tag/previewNumber 正负例全部通过。
- 修复仅限 contract 编排：`.github/scripts/test-desktop-release-contract.sh` 优先使用显式 `PYTHON`，否则选择具备 `tomllib`+`yaml` 的 Python ≥3.11（含常见 Homebrew/pyenv 路径），通过临时 PATH shim 让 validators、helpers 和 subprocess 共用同一 `python3`；找不到时明确失败。
- 未放宽 #51 生产校验、未改 fixture 的 Preview.5 RELEASE-STATUS/Info.plist/manifest 字段、未改发布流程。Post-merge 验证：完整 contract 默认 PATH 与模拟系统 Python 3.9 PATH 均 **PASS=36**；`desktop/scripts/test_desktop_gate_artifact.py` **12 tests OK**；`bash -n`、`git diff --check` 通过。
