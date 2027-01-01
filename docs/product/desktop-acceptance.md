# Desktop Productization 验收报告（MIN-100 / 产品化-07）

状态：**BLOCKED（最终 CI 工件未生成；本地自动化证据见下）**
日期：2027-01-01
范围：MIN-94..99 的收口验收。原则：只用 **GitHub Actions 产出的最终工件** 在干净 macOS 上验收；本地只做源码、调试测试、格式检查和已有工件只读核对。未执行项明确写 `BLOCKED`/`UNEXECUTED`，不以未签名 Preview 或源码树运行冒充正式产品。

## 1. 工件与门禁现状

| 检查 | 结果 | 证据 |
| --- | --- | --- |
| 本次 MIN-94..99 提交的 CI 工件 | **BLOCKED** | 分支 `dsh-15c80e2e-a041` 仅在隔离工作树提交，尚未 push/开 PR/触发 CI；CI 只在 tag/PR 流程产出工件 |
| 最近已发布 Desktop 工件 | 仅旧版 Preview | `desktop-v0.0.2-preview.2`（2027-01-01T07:01:35Z，UNSIGNED/NOT NOTARIZED），早于本次产品化提交，不含 MIN-96..99 变更 |
| 官方签名/公证凭据 | **BLOCKED** | 本机无 Apple Developer ID/notarization 凭据；仓库策略要求 GitHub Actions 凭据门禁 |
| 本地 release 构建/打包 | 未执行（遵守策略） | 仅运行源码与调试测试 |
| GPL-3.0 sing-box 分发法律确认 | **BLOCKED** | MIN-96 已加入许可证文本、第三方声明与对应源码提供说明；最终分发路径需产品经理/监督者确认 |

## 2. 本次已执行的自动化验证（源码树，仅调试/单测）

| 命令 | 结果 |
| --- | --- |
| `cargo test --locked --manifest-path desktop/Cargo.toml` | **163 passed, 0 failed**（bin）+ **8 passed**（harness） |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib helper_service` | **15 passed** |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib rules::tests` | **4 passed** |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib metadata_only_rule_switch` | **1 passed**（真实捕获运行时：仅元数据不保存请求/响应体、转发不变） |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib installed_service_policy` | **1 passed** |
| `cargo check --locked --manifest-path desktop/Cargo.toml` | 0 errors |
| `cargo check --locked --manifest-path crates/proxybot-engine/Cargo.toml --all-targets` | 通过（12 crates） |
| `python3 -m py_compile ...` / 打包契约 fixture | MIN-96 在 `.github/scripts/test-desktop-release-contract.sh` 中用假 fixture 验证缺件/篡改/许可证门禁（仅 contract test，**不是**真实 release 工件） |

> engine 全量测试中常见环境依赖失败：`gateway::wireguard_daemon::tests::{stop_does_not_signal_a_reused_or_foreign_pid, profile_stop_and_status_are_confined_and_never_signal_other_profiles}` 因本机测试环境无法 capture canonical command for pid 失败；与本次改动文件无关（未修改 wireguard_daemon）。CLI/Lite Windows 边界不在本次 Desktop 验收范围。

## 3. 三条用户旅程验收矩阵

| 旅程 | 自动化/模型证据 | 干净 macOS + 最终 CI 工件 | 结论 |
| --- | --- | --- | --- |
| A. 调试网页/App 请求（HTTP 代理） | headless：首页目标选择→自动选 HTTP 代理→四步向导→测试连接（仅真实观察到新请求才通过）→停止并恢复（真实 Disconnect 后才显示已停止）；全部 163 测试通过 | **UNEXECUTED**（无最终工件） | 自动化 PASS；工件验收 **BLOCKED** |
| B. 不读取代理的 App/整台设备（局域网透明网关） | 向导授权/运行时门禁模型 PASS；规则预设拒绝/生效矩阵 PASS；host_service 状态机/恢复/卸载假系统测试 42 passed；真实 sing-box 需 root/TUN/pf 的端到端 **UNEXECUTED** | **UNEXECUTED**（无最终工件、无真实手机、无 root/TUN/pf 验收） | 自动化 PASS；端到端 **BLOCKED** |
| C. 跨网络接入（WireGuard） | 向导客户端要求/握手未知不显示成功 PASS；helper 协议 15 passed；真实手机导入配置/上线/捕获端到端 **UNEXECUTED** | **UNEXECUTED**（无最终工件、无真实手机） | 自动化 PASS；真机 **BLOCKED** |

## 4. 生命周期、升级/回滚、恢复与卸载

| 项目 | 证据 | 结论 |
| --- | --- | --- |
| 首次授权（系统弹窗，无终端/sudo） | `host_service` 假系统状态机覆盖；`RealHostSystem::request_system_authorization` 当前返回 BLOCKED（未链接 SMAppService/Authorization Services） | **BLOCKED**（真实系统授权未链接） |
| 睡眠/唤醒、Wi‑Fi/有线切换、LAN IP 变化收敛 | `host_service` 状态机 + 残差检查单元测试通过 | 自动化 PASS；真实 Mac **UNEXECUTED** |
| helper 崩溃/应用崩溃恢复 | 状态机事件覆盖 `HelperCrashed`/`UncleanShutdownDetected`；真实权限清理未执行 | 自动化 PASS；真实 **BLOCKED** |
| 旧版本 helper 升级/版本不匹配拒绝 | helper 协议版本/helper/runtime 版本匹配测试 15 passed；`launchd` plist 策略校验测试通过 | 自动化 PASS；真实升级 **UNEXECUTED** |
| 卸载保留/删除数据 | 状态机 + `apply_data_policy` 假文件测试通过；真实服务卸载需系统授权 | 自动化 PASS；真实卸载 **BLOCKED** |
| 停止幂等与恢复失败真实上报 | 状态机 + 残差报告测试通过；失败不显示成功 | PASS（自动化） |

## 5. 需 Codex 复核后执行的外部步骤

1. 审核并合并本次聚焦提交（或创建聚焦 PR），在 CI 产出包含内置 sing-box/网关 sidecar/许可证材料的新 Desktop 工件。
2. 在干净 macOS（未安装 sing-box/WireGuard/开发工具）下载 CI 工件，按本报告第 3/4 节逐项执行三条旅程、升级/回滚、退出/崩溃恢复、卸载与残留检查。
3. 提供 Apple Developer ID/notarization 凭据并完成签名/公证门禁；在此之前稳定版发布结论必须保持 **BLOCKED**，Preview 不得作为正式产品。
4. 完成 GPL-3.0 分发/源码提供路径的内部确认（MIN-96 已提供许可证/第三方声明/源码提供说明，法律结论需产品经理/监督者确认）。

## 6. 已知限制与风险

- 本地开发树（非打包）没有 `Resources/runtime-manifest.json` 与内置组件，因此 `runtime_ready=false`，首页显示“需要修复安装”是诚实结果；正式验收必须用 CI 打包工件。
- `RealHostSystem` 的 SMAppService/Authorization Services 桥接、真实 helper IPC/特权清理尚未链接；用户点击“授权后台服务”会被如实提示当前构建未接入系统授权，不会伪造成功。
- 设备归属范围（Selected devices）已由引擎支持并生成真实 `--devices` 文件，但桌面界面尚无设备选择器，规则页显示为“可通过配置文件指定”，不提供会失败的假开关。
- `block_quic`/设备范围修改在下次开始网关时生效；`content_mode`（仅元数据）对后续新请求即时生效，历史已保存内容不自动删除。
- 透明网关/WireGuard 的 L3/L4 流证据固定仅元数据；HTTP/HTTPS 请求/响应体是否保存由“仅元数据”开关控制，HTTPS 明文仍依赖用户信任证书且无证书固定。
- 本次未本地构建/打包 release；未合并、未打 tag、未发布稳定版。
