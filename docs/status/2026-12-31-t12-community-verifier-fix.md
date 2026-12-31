# R8 / T12 — community verify-artifact 版本/标签元数据校验修复（2026-12-31）

结论：**已修复 MIN-83 / T12 中 community `verify-artifact` 单独放行 manifest `release.version` / `release.tag` / `release.previewNumber` 篡改的工具缺口。** 合法已发布 Preview.5 工件继续 exit 0；仅篡改上述任一 release 字段、删除字段或改成错误类型时，community `verify-artifact` 现自身 exit 1；policy / 归档资产 / notice / SBOM / UNKNOWN 校验行为未放宽；组合 `desktop_release_package.py verify` 保留。

范围/边界：独立 worktree `/Users/doug/ai/system/proxybot/.agents/worktrees/fix-t12-community-verify-version`，分支 `fix/t12-community-verify-version`，基于 main `acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3`。仅修改 `.github/scripts` 社区校验器及直接相关测试，并新增本报告。**未**修改产品 runtime、许可证策略/哈希/notice-preserved 语义、发布工作流、版本、PR #50；**未**本地 release build / 打包 / tag / release；**未** commit / push。主 checkout 及其未跟踪报告未改动。

## 1. 根因与职责定位

- `desktop_community_release_policy.py verify-artifact` 原先只读取 manifest 的 `release.channel`、`release.preview` 与 `signing` 字段，随后校验归档哈希、notice/license/SBOM/inventory、UNKNOWN 计数、sidecar 等；**没有把 manifest 的版本/标签身份绑定到任何受信来源**。
- 因此仅把已发布 Preview.5 manifest 的 `release.version` 改成错误值（tag/previewNumber/assets 不变），或仅篡改 `release.tag` / `release.previewNumber` 时，community 校验器仍打印 `COMMUNITY_ARTIFACT_VERIFY: PASS` 并 exit 0。
- `desktop_release_package.py verify` 已有 `TAG_RE` / `parse_tag` 的受信标签语法与身份检查，并检查 `release.version`、`release.previewNumber`、`source`、`bundle.version`、归档名等，所以组合门禁会 exit 1；但 community 脚本单独调用时缺口存在。

## 2. 最小修复

修改 `desktop_community_release_policy.py`：

1. 复用 package 校验器的受信标签语法/解析函数 `TAG_RE`、`parse_tag`（通过 `load_package_module()` 只读加载 `desktop_release_package.py`），不硬编码 `0.0.1` 或其他版本号。
2. 新增 `validate_release_metadata(...)`，在 manifest 与受信 archive/bundle 内容之间做交叉一致性校验：
   - `release.tag` / `release.version` / `release.previewNumber` / `release.channel` / `release.commit` 必须存在且为字符串（缺失、`null`、整数、布尔、列表、对象均拒绝）；
   - tag 必须匹配 package 的 `TAG_RE` 且为 Preview 标签；
   - `release.version`、`release.previewNumber`、`release.channel` 必须与 tag 解析结果一致；
   - `release.preview` 仍要求 `true`；`source.tag/version/commit`、`bundle.version` 必须与 `release` 一致；
   - 归档名必须等于由已验证 tag/version 推导出的 `proxybot-desktop-<version>-preview-macos-arm64.tar.gz`；
   - **受信 archive 内** `ProxyBot.app/Contents/Info.plist` 的 `CFBundleShortVersionString` / `CFBundleVersion` 必须等于 `release.version`；
   - **受信 archive 内** `RELEASE-STATUS.txt` 的 `tag= / version= / commit= / channel= / preview=` 元数据行必须与 manifest `release` 一致，且 app bundle 内副本与归档根副本一致；
   - 归档解析后保留 `ProxyBot.app/` 下全部条目的原始内容以读取 `Info.plist`，不改变既有 required files / notice / inventory / SBOM 校验顺序或语义。
3. 对 `manifest`、`release`、`signing` 的非对象形态增加类型守卫，避免篡改 JSON 类型时异常栈或放行。
4. `validate-policy`、`community_policy_failures`、strict inventory / `--require-clear`、UNKNOWN notice-preserved、sidecar/asset/policy 校验未改动。组合 `desktop_release_package.py verify` 保留且不再被 community 脚本绕过。

改动文件：

- `.github/scripts/desktop_community_release_policy.py`（修复）
- `.github/scripts/desktop_community_release_policy_test.py`（新增独立 Python 回归测试）
- `.github/scripts/test-desktop-release-contract.sh`（扩展 fake/static contract 负例）
- `docs/status/2026-12-31-t12-community-verifier-fix.md`（本报告）

## 3. 复现与修复前后实际退出码

只读复用 R7 Preview.5 工件 `/private/tmp/proxybot-r7-t12-2026-12-31/license/preview5-artifact`，在 `/private/tmp/proxybot-r8-t12-verifier` 下通过 symlink + 复制 manifest 生成篡改副本，不修改 R7 工件、不重新打包。

| 场景 | 修复前 community `verify-artifact` | 修复后 community `verify-artifact` | 修复后 `desktop_release_package.py verify` |
| --- | --- | --- | --- |
| 合法 Preview.5（未篡改） | exit 0，`COMMUNITY_ARTIFACT_VERIFY: PASS ... notice_preserved=true rune_a11y=UNKNOWN required_texts=5` | **exit 0**，同上 | exit 0 |
| 仅 `release.version=9.9.9` | **exit 0（误放行）** | **exit 1**，`release.version differs from release.tag version` | exit 1（保留） |
| 仅 `release.tag=desktop-v0.0.1-preview.9` | **exit 0（误放行）** | **exit 1**，`release.previewNumber differs from release.tag preview number` | exit 1（保留） |
| 仅 `release.previewNumber=9` | **exit 0（误放行）** | **exit 1**，`release.previewNumber differs from release.tag preview number` | exit 1（保留） |

修复前日志：`evidence/legal-preview5-before.log`、`evidence/community-before-*.log`、`evidence/package-before-*.log`。
修复后日志：`evidence/legal-preview5-after.log`、`evidence/community-after-*.log`、`evidence/package-after-*.log`。

## 4. 测试覆盖与结果

1. 独立 Python 测试：
   - 命令：`PYTHONDONTWRITEBYTECODE=1 python3 .github/scripts/desktop_community_release_policy_test.py --artifact-dir /private/tmp/proxybot-r7-t12-2026-12-31/license/preview5-artifact`
   - **exit 0，`COMMUNITY_POLICY_VERIFIER_TEST_OK cases=43 artifact_e2e=True`**。
   - 其中 28 个纯元数据单测：合法身份、version/tag/previewNumber 篡改、stable tag、缺失各字段、`release` 缺失、错误类型（int/bool/list/null）、source/bundle/archive 名不一致、Info.plist 缺失/版本不一致、RELEASE-STATUS 缺失/字段不一致/格式错误/app 副本不一致。
   - 15 个 Preview.5 端到端用例：合法 Preview.5（notice_preserved=true、rune_a11y=UNKNOWN）、11 个 manifest 篡改/缺失/类型错误副本、组合 package verify 仍拒绝、篡改 owner policy 版本仍拒绝、篡改归档资产字节仍拒绝。
2. Contract 测试（已确认仅 fake/static fixture，不构建/打包真实工件）：
   - 命令：`PYTHONDONTWRITEBYTECODE=1 bash .github/scripts/test-desktop-release-contract.sh`
   - **exit 0，`DESKTOP-RELEASE-CONTRACT RESULT: PASS=35`**。
   - 新增 9 个 community manifest 负例（version/tag/previewNumber 篡改、缺失、错误类型）与 1 个组合 package verify 检查，均出现在 `evidence/contract-test.log`。
3. 既有行为不回归：contract 测试覆盖 community policy validate、inventory/SBOM/notice 正例、UNKNOWN rune-a11y 保留、strict `--require-clear` 不变、policy 字段/哈希篡改与 archive/SBOM/notice 资产负例、sidecar 负例等；独立测试额外复跑 tampered policy 与 tampered archive asset 负例，均 exit 1。合法 Preview.5 的 `notice_preserved=true rune_a11y=UNKNOWN required_texts=5` 保持不变。

## 5. 证据与 MANIFEST

- 证据目录：`/private/tmp/proxybot-r8-t12-verifier/`
  - `evidence/`：修复前后社区/package 日志、`python-verifier-test.log`、`contract-test.log`、`summary.txt`。
  - `negative/`：基于 R7 Preview.5 的只读 symlink + 篡改 manifest 副本（version/tag/previewNumber）。
  - `MANIFEST.sha256`：覆盖 `evidence/` 下全部证据文件，生成后 `shasum -a 256 -c MANIFEST.sha256` 全部 OK。
- 脱敏：证据仅含公开 Preview.5 元数据、合成测试 fixture、命令退出码与校验器诊断；无 CA/私钥、无真实 headers/cookie/body、无秘密。敏感串扫描无命中。

## 6. 风险与剩余 T12 缺口

- 本修复使 community `verify-artifact` 独立覆盖 release.version/tag/previewNumber 的篡改、缺失、类型错误，并把 manifest 身份绑定到 archive 内 `Info.plist` 与 `RELEASE-STATUS.txt`，不再依赖待验证 manifest 单字段自比。
- 组合 `desktop_release_package.py verify` **仍需保留**：它还覆盖 community 脚本未全部重复的严格约束（例如 bundle id/executable、icon 元数据、归档条目非链接/无重复/无未列出文件、签名/notarization 声明、完整 files 记录等）。两者是互补门禁，不应删除 package verify。
- 仍存在 R7 报告已列出的 T12 其他缺口（不属于本次版本元数据工具修复范围）：Web/API/SSE 的 WireGuard peer/handoff secret 哨兵注入、模板注入专项测试、8 个慢连接占满时正常 GET 的语义裁决；MIN-83 仍保持 In Progress。
- 本次未 commit/push，保留清晰 diff 供监督复核；主 checkout 与 R7 工件/报告未改动。
