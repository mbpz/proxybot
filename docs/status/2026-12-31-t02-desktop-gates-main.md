# T02 Desktop 全功能自动化与真实 arm64 binary gates（main / Preview.5）

- 日期：2026-12-31（Asia/Shanghai）
- issue：MIN-73 / FULLTEST-T02
- 基线 main：`acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3`
- 结论：**保持 In Progress**。7 个消费外部 CI 二进制的 shell gates 全部 PASS；`min53/min55/min65` 因脚本内部调用 `desktop_release_package.py package` 重新生成 App/tar，按 CI-only 打包政策记 `BLOCKED_POLICY`、未执行、未用本地替代。main 基线 `acb8f2b` 的干净只读 worktree `/private/tmp/proxybot-main-acb8f2b` 上 desktop debug `cargo test --locked` 连续 5/5 全量 PASS（77+8），clippy/fmt PASS；同时保留早先 `git archive acb8f2b` 同源树的 1/8 运行并发时序 flake 日志（按 R7 不掩盖）与当前主 checkout（PR #50 分支）的独立 branch debug 日志（不计入 main T02）。未改产品源码、未 commit/push、未打包、未触碰正式 profile/Applications/CA。

## 固定工件与宿主

| 项 | 值 |
| --- | --- |
| Desktop 已发布 CI 工件 | `/private/tmp/proxybot-r2-desktop-preview5-2026-12-31/proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz` |
| tarball SHA-256 | `c2e35bcd0a5453257c7cdbadaba2b1d5a01c036d90342fe5e145be526b8ee5bf` |
| manifest source.commit / tag | `acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3` / `desktop-v0.0.1-preview.5` |
| GUI SHA-256（解包） | `2924872b431d5a78c4dabe86239bee82d60b92dd03d62db72ec8902b4a0bfae5` |
| bundled sidecar proxybot 2.2.0 SHA-256 | `0de9c3fa8c1cbda97eff374f840358ef33f4ada4773fcf98d4fd545cb358f2d3` |
| 签名校验 | `codesign --verify --deep --strict` valid on disk；`Signature=adhoc`，`TeamIdentifier=not set`（unsigned preview，非 Developer ID / 非 notarized） |
| 解包位置（只读输入副本） | `/private/tmp/proxybot-r11-t02-2026-12-31/artifact` |
| 宿主 | macOS 27.3.1 (26C91), Darwin 27.3.0, arm64, 10 CPU, 16 GiB RAM，console GUI 会话存在 |
| 当前主 checkout | `01078391519174274a5da783932b415db8f5dd0f`（`fix/min82-input-latency`，PR #50 代码，比基线多 3 个未合并 commit：`012a3a3/30d41d6/0107839`，含 R4 额外 frame 改动）。`desktop/scripts` 与基线 `acb8f2b` 逐字节一致；所有 gate 证据来自 Preview.5 工件。该 checkout 上运行的 `cargo-test.log`/`cargo-clippy.log`/`cargo-fmt.log` 仅作为 **PR #50 分支 debug** 证据，**不计入 main T02**。 |
| main 基线 debug worktree | `/private/tmp/proxybot-main-acb8f2b`（`git worktree add --detach` checkout `acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3`）；`git status` 干净、无 `page_reveal_pending` 性能补丁、`desktop/scripts` 与当前 checkout 逐字节一致；debug 复用 `CARGO_TARGET_DIR=/Users/doug/ai/system/proxybot/desktop/target`（非 release，不新建 target 目录）。`worktree-main-*` 日志为 main T02 基线证据。 |
| 默认 profile/端口基线 | `~/Library/Application Support/ProxyBot` 元数据哈希前后均为 `49f289b872b61615a6eba31c1df408d0550ab62aa91e52f0f7f82c05ed9f4c71`；运行后无残留 ProxyBot 进程，8090 无监听 |

## 要求 → 命令 → 是否只读外部 CI 工件 → 结果

所有命令均在 `/Users/doug/ai/system/proxybot` 下执行（基线源码树执行项单独标注），`GUI=/private/tmp/proxybot-r11-t02-2026-12-31/artifact/ProxyBot.app/Contents/MacOS/ProxyBot`，`OUT=/private/tmp/proxybot-r11-t02-2026-12-31`。

| # | 要求 | 命令 | 只读外部 CI 工件 | 结果 |
| --- | --- | --- | --- | --- |
| 1 | 冷启动/导航/主题/中文 IME/虚拟列表/清除/退出清理 | `desktop/scripts/headless-gate.sh "$GUI" "$OUT/gates/headless-gate"` | 是 | **PASS** rc=0（10,000 行临时 profile 虚拟列表、中文 IME/粘贴、确认清除、bridge joined/tasks stopped） |
| 2 | Devices confirmed/revoked 与 rename/revoke；Setup peer 一次性显示/清除；Gateway bundled sidecar typed error；退出清理 | `desktop/scripts/d5-headless-gate.sh "$GUI" "$OUT/gates/d5-headless-gate"` | 是 | **PASS** rc=0（`WireGuard peer state not initialized`，非 host-not-configured；hidden tree 无 `PrivateKey`） |
| 3 | 无 host program 时 Gateway 控制返回 typed honest error | 复制外部 GUI 到无 `Resources/bin` 的临时目录后 `d5-headless-gate.sh "$OUT/raw-nosidecar/ProxyBot" "$OUT/gates/d5-headless-gate-nosidecar"` | 是（仅复制外部二进制，无打包；SHA 同 GUI） | **PASS** rc=0（`gateway host program is not configured`） |
| 4 | Traffic 虚拟列表/过滤/详情/暂停恢复/older 分页/HAR/窄窗 | `desktop/scripts/d4-traffic-gate.sh "$GUI" "$OUT/gates/d4-traffic-gate"` | 是 | **PASS** rc=0（regular 920x720 与 narrow 640x520；状态 `phase=stopped`、`traffic_loaded_rows<=128`、`traffic_detail_cache_entries=0`） |
| 5 | Guide 首开提示/920x720/窄窗/Setup/Gateway 入口 | `desktop/scripts/min54-guide-gate.sh "$GUI" "$OUT/gates/min54-guide-gate"` | 是 | **PASS** rc=0 |
| 6 | 真实 LAN CA URL/QR、`ca_port=0` 不造 URL | `desktop/scripts/min61-lan-gate.sh "$GUI" "$OUT/gates/min61-lan-gate"` | 是 | **PASS** rc=0（`expected_lan=192.168.3.207 (ifconfig:en1)`；`ca=未监听` 且无 `http://:0`） |
| 7 | 公开 CA QR 解码到页面 URL、不可用态、Gateway Wi-Fi/高级 WireGuard 分流 | `desktop/scripts/min66-ca-qr-gate.sh "$GUI" "$OUT/gates/min66-ca-qr-gate"` | 是 | **PASS** rc=0（QR 解码 `http://192.168.3.207:51446/`，非 `/ca.crt`） |
| 8 | Gateway typed 只读 doctor（BLOCKED/UNKNOWN）、滚动可达、确认弹窗边界 | `desktop/scripts/min69-doctor-gate.sh "$GUI" "$OUT/gates/min69-doctor-gate"` | 是 | **PASS** rc=0（SingBox `overall=BLOCKED` 2 blocked/1 warning/2 unknown/14 checks；WireGuard `overall=BLOCKED` 1 blocked/1 warning/0 unknown/10 checks；920/640/620 视口边界通过） |
| 9 | MIN-53 真实打包 App sidecar/WG start-stop | `python3 -I desktop/scripts/min53-gateway-sidecar-gate.py --desktop-binary ... --gateway-host-program ... --base-commit acb8f2b... --tag desktop-v0.0.1-preview.5 --output-dir ...`（**未执行**） | **否**：脚本始终调用 `desktop_release_package.py package`（第 409-410 行）生成 App/tar，无复用既有工件选项 | **BLOCKED_POLICY** |
| 10 | MIN-55 WG profile 隔离 | `python3 -I desktop/scripts/min55-wg-profile-gate.py --desktop-binary ... --gateway-host-program ... --base-commit ... --tested-commit ... --output-dir ...`（**未执行**） | **否**：脚本始终调用 `package`（第 409 行） | **BLOCKED_POLICY** |
| 11 | MIN-65 公开 CA HTTP 页面（8090/override/conflict） | `python3 -I desktop/scripts/min65-ca-page-gate.py --desktop-binary ... --gateway-host-program ... --base-commit ... --output-dir ...`（**未执行**） | **否**：脚本始终调用 `package`（第 195 行） | **BLOCKED_POLICY** |
| 12 | Debug `cargo test`（main 基线） | 干净 worktree `/private/tmp/proxybot-main-acb8f2b`（HEAD `acb8f2b`，`git status` 干净）：`cargo test --locked --manifest-path desktop/Cargo.toml` | 源码 debug（非 release） | **PASS（5/5）**：5 次全量均 rc=0（77+8 passed），日志 `OUT/logs/worktree-main-cargo-test-1..5.log`。另保留早先 `git archive acb8f2b` 同源树 8 次全量中 1 次 rc=101 的并发时序 flake（`OUT/logs/baseline-cargo-test-1.log`：`d5_runtime_tests::d5_real_engine_backend_headless_devices_setup_gateway_roundtrip`，`cannot click "d5-gateway-start-wireguard" ... clipped outside visible bounds`），该同源树单测 5/5 PASS、`--test-threads=1` rc=0；按 R7 保留首失败，未放宽断言/未修复源码 |
| 13 | Debug `cargo clippy`（main 基线） | 同上 worktree：`cargo clippy --locked --manifest-path desktop/Cargo.toml --all-targets -- -D warnings` | 源码 debug | **PASS** rc=0（`worktree-main-cargo-clippy.log`） |
| 14 | Debug `cargo fmt`（main 基线） | 同上 worktree：`cargo fmt --manifest-path desktop/Cargo.toml -- --check` | 源码 debug | **PASS** rc=0（`worktree-main-cargo-fmt.log`） |
| 15 | stale lock 恢复（补充证据） | 同上 worktree：`cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml stale_and_corrupt_discovery_is_recovered_but_unsafe_is_rejected` | 源码 debug | **PASS** rc=0（1 passed，`worktree-main-engine-stale-lock.log`） |
| 16 | root/SingBox/TUN/pf 真机、物理设备、Developer ID/公证、真实用户 Applications/profile | 不在本包执行 | — | **BLOCKED/归属 T06/T07/T08/T11/T13**（min69 已如实显示当前环境 `BLOCKED`） |

## 功能覆盖对照（以真实 gate 输出为准，未混同环境 BLOCKED 与自动化 PASS）

1. **冷启/导航/退出清理**：`headless-gate`、`d5-headless-gate`、`d4-traffic-gate` 均通过；状态断言 `phase=stopped`、`bridge_joined=true`、`tasks_stopped=true`、d5 另有 `bridge_closed=true`。运行后默认 profile 元数据哈希未变、无残留进程/8090 监听。
2. **Traffic**：真实 d4 gate 覆盖过滤、详情按需加载与关闭清理、暂停/恢复、older 分页、显式 HAR、regular/narrow 视口与有界缓存；`cargo test` 中 `d4_traffic_100k_history_filter_scroll_cache_and_continuous_events_are_bounded`、`d4_traffic_detail_ws_tls_export_curl_and_sensitive_cleanup`、`d4_traffic_live_filter_pause_gap_and_concurrent_pagination`、`d4_traffic_filter_pagination_parity_with_core_fixture_and_narrow_window` 覆盖 100k 历史、WS/TLS 详情、实时暂停/缺口/并发分页、缓存边界与脱敏（main worktree 运行中这些用例均通过；flaky 用例不在此组）。
3. **Devices**：真实 d5 gate 用临时 profile 的 confirmed 设备执行 rename/notes/revoke 与列表刷新；单元测试覆盖 confirmed/inferred/unknown/revoked 标签、过滤与操作；peer 一次性配置默认隐藏、显式显示后离开/清理即丢弃，hidden/final tree 无 `PrivateKey`。
4. **Gateway**：真实 d5 的 bundled sidecar 分支返回 `WireGuard peer state not initialized`（证明调用了随包 sidecar，而非 host-not-configured），无 sidecar 复制分支返回 `gateway host program is not configured`（typed honest error，未伪造 running）；min69 在真实非 root/无 SingBox 环境显示 `overall=BLOCKED`（含 root/privileges、SingBox 等 blocked/unknown 项）。真实 WireGuard start/stop 与 profile 隔离仍由 BLOCKED_POLICY 的 min53/min55 覆盖。
5. **Setup/Guide**：min61/min66 使用真实 LAN IP `192.168.3.207` 生成 canonical `http://<lan>:<port>/` 页面 URL 与可解码 QR；`ca_port=0` 显示 `ca=未监听`、不生成假 URL，且不暴露 `198.18.0.1`；min54 覆盖首开提示与 Guide 的 920x720/窄窗可操作。真机扫码路径归 T05。
6. **profile/恢复**：桌面 debug tests 覆盖同 profile Busy、schema、断线重连、租约释放、端口冲突清理（`real_engine_busy_and_schema_errors_are_typed_without_mock_fallback`、`real_engine_busy_reconnect_adopts_worker_event_stream_without_manual_refresh`、`real_engine_profile_start_query_clear_and_lease_release`、`real_engine_proxy_port_conflict_reports_error_cleanup_and_retry` 等）；引擎 stale/corrupt lock 恢复定向测试 PASS；真实打包 App 的 WireGuard profile 隔离（min55）仍 BLOCKED_POLICY。

## 失败、阻塞与判定

- **main 基线 debug 结果**：干净只读 worktree `/private/tmp/proxybot-main-acb8f2b`（`acb8f2b`，无未合并性能补丁）上 `cargo test --locked --manifest-path desktop/Cargo.toml` 连续 5 次全量 rc=0（每次 77+8 passed），`cargo clippy --locked ... --all-targets -- -D warnings` rc=0，`cargo fmt ... -- --check` rc=0；日志为 `OUT/logs/worktree-main-*`。
- **早先同源树 flake（保留，未掩盖）**：`git archive acb8f2b` 解出的同源树（非 worktree）8 次全量中 1 次 rc=101，失败日志在 `OUT/logs/baseline-cargo-test-1.log`（`src/d5_runtime_tests.rs:1488:12`，元素框 `[218, 1089, 158.92188, 27]` 被裁剪出可见区 `[206, 104, 698, 514]`）；同一源码单测连续 5 次 PASS，`--test-threads=1` 全量 PASS，说明与并行时序/滚动可见性判定有关。按 R7 未放宽断言、未修复产品/测试源码，保留原始失败。
- **PR #50 分支 debug（非 main T02）**：当前主 checkout `0107839`（`fix/min82-input-latency`，含 R4 额外 frame 改动/未合并性能补丁 `012a3a3`）上同一测试 4 次全量中 2 次失败（首跑超时 `D5 runtime condition timed out ... gateway_error=None last=gateway doctor updated: wireguard`，rerun1 同指纹，rerun2/3 PASS）；单测 5/5 PASS。`OUT/logs/cargo-test.log`、`cargo-test-rerun-*`、`cargo-test-serial.log`、`cargo-test-repro-*`、`cargo-clippy.log`、`cargo-fmt.log` 均属于该分支，不能作为 main T02 证据。
- **工具/政策缺口**：`min53-gateway-sidecar-gate.py`、`min55-wg-profile-gate.py`、`min65-ca-page-gate.py` 都内置重打包，无法只读消费已发布 Preview.5 工件；按政策记 `BLOCKED_POLICY`，未运行、未本地替代。其默认 tag 还分别为 preview.4/preview.6（若未来执行需显式传 `--tag desktop-v0.0.1-preview.5`）。
- **环境阻塞（按 issue 归属，不写 PASS）**：root/TUN/pf/SingBox、真实 WireGuard/TUN 真机、物理手机扫码与 PIN/Gateway 真机、Developer ID/公证/Gatekeeper、真实用户 Applications/profile 不在本包自动化范围；min69 已如实观测到当前环境 `BLOCKED`。

## 下一最小包

1. **工具包（政策合规）**：为 min53/min55/min65 增加只读既有工件模式（校验已发布 tar/App 与 sidecar，不调用 `package.py`），或在 CI 打包 job 内运行它们；随后对 Preview.5（`--tag desktop-v0.0.1-preview.5`）重跑，补齐真实打包 App 的 sidecar start/stop、WireGuard profile 隔离与 CA HTTP 页面覆盖。
2. **稳定性包**：干净 main worktree 5/5 通过，但早先 `git archive acb8f2b` 同源树仍出现 1/8 的 `d5_real_engine_backend_headless_devices_setup_gateway_roundtrip` 并行时序/滚动可见性 flake，建议修复并复核（不放宽断言、不掩盖 flake）。
3. 两项完成后重跑本报告全部命令；若自动化全绿且仅剩环境项 BLOCKED，再评估 T02 标 Done。当前 **In Progress**。

## 证据与脱敏

- 证据根目录：`/private/tmp/proxybot-r11-t02-2026-12-31`
- 退出码：`OUT/gates/exit-codes.txt`、`OUT/logs/worktree-main-exit-codes.txt`；日志：`OUT/logs/`（main 基线 debug 为 `worktree-main-*`；PR #50 分支 debug 为 `cargo-*`；早先同源树 archive 运行为 `baseline-cargo-*`，三者明确区分）；各 gate 截图/AX tree/status：`OUT/gates/<gate>/`
- 校验与宿主/清理记录：`OUT/logs/artifact-verification.txt`、`OUT/logs/host-and-cleanup.txt`、`OUT/logs/gate-policy-inspection.txt`、`OUT/logs/secret-scan.txt`
- `OUT/logs/secret-scan.txt`：gates/logs 中无 PEM 私钥、WireGuard `PrivateKey =` 或 `Authorization: Bearer` 命中；`ca.key` 仅作为 UI 警告文案出现在 AX tree 文本中；d5 的“显式显示”捕获只写临时目录并已随临时 profile 删除，未进入证据。
- 证据 SHA-256 清单：`OUT/MANIFEST.sha256`（覆盖 `gates/`、`logs/` 与本报告副本；GB 级解包二进制与基线源码树的哈希另记于 `logs/artifact-verification.txt`，不重复入清单）。
