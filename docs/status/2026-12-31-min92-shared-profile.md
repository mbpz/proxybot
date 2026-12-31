# MIN-92 — Lite 与 Desktop 共用同一产品 profile 和 CA

- **日期：** 2026-12-31
- **会话：** D11（DeepSeek Harness 执行会话）
- **工作树 / 分支：** `.agents/worktrees/dsh-46344350-cfab` / `dsh-46344350-cfab`
- **PR：** https://github.com/mbpz/proxybot/pull/82
- **基线：** `main@954b49d`（fetch 后 `origin/main` 同为此提交）
- **范围：** Lite CLI 与 Desktop Rune 共用同一正式产品 profile/CA；保留显式隔离
  data-dir 测试能力；不改 Linear、不操作手机/ADB、不碰 root Gateway 或正式用户
  profile、不做本地 release build/package/tag/发布。

## 0. 结论与产品语义

代码里 Lite 与 Desktop 的默认目录原本都已指向
`~/Library/Application Support/ProxyBot`（Windows: `%LOCALAPPDATA%\ProxyBot`），
但实现存在关键缺口：Desktop 不发布 `profile.json` 发现、Desktop 使用
`rules/rules.yaml` 而 Lite 使用 `rules/apps.yaml`（共享规则实际不共享）、
两端都不上报公开 CA 指纹、旧独立 profile 无诚实提示、Lite `uninstall --purge`
可在 Desktop 仍持有 profile 时删除共享数据。本提交闭合这些缺口。

采用的产品语义（已写入 `docs/profile-sharing.md`）：

1. **正式共享目录**：macOS `~/Library/Application Support/ProxyBot`，Windows
   `%LOCALAPPDATA%\ProxyBot`。Lite 与 Desktop 默认共用同一 profile，包括同一
   `ca.pem`/`ca.key`、`history.sqlite`、`rules/apps.yaml`、
   `rules/passthrough.txt`、Gateway/WireGuard 状态。
2. **所有权 / 并发策略**：**独占单写者 + 明确拒绝，不做同时只读附着，不做自动
   所有权迁移**。OS `profile.lock` 是唯一权威；第二端在打开 SQLite/CA/监听器/
   写 discovery 之前失败（`ProfileError::Busy`），给出占用客户端（`ProxyBot Lite`
   / `ProxyBot Desktop`）、版本、PID/instance，Lite 占用时给出既有 UI URL。
   切换客户端必须顺序执行：先停止当前 owner，再启动另一端；桌面 Reconnect 只对
   同一已配置 profile 重试，不切换 profile、不回落 Mock。
3. **发现协议 v2**：`profile.json` 增加 `client`（`lite`/`desktop`）与
   `ca_fingerprint_sha256`（**公开** `ca.pem` DER 的 SHA-256，不含 `ca.key`）。
   v2 允许 Desktop 无 Web UI：`ports.web=0` 且 `ui_url=""`，无 CA 页面时
   `ports.ca=0`；`proxy`/`transparent` 仍必须非零。读者仍接受 v1 旧 Lite 元数据
   用于 busy 诊断（默认 `client=lite`、无指纹）；只认识 v1 的旧二进制会把 v2
   当无效 discovery 拒绝（只显示通用 busy，不信任/不回显），OS 锁仍生效。
4. **共享 CA / 历史 / 规则**：不复制 `ca.key`、不放宽权限、不双写 SQLite。两端
   读取同一 CA 证书/私钥文件、同一 SQLite schema/历史、同一规范规则
   `rules/apps.yaml`，并各自在启动/Setup 报告 profile 路径与公开 CA SHA-256。
   Desktop 旧 `rules/rules.yaml` 仅在规范文件不存在时非破坏性重命名为
   `apps.yaml`；两者并存时以 `apps.yaml` 为准、保留旧文件并显示 notice，绝不
   静默合并/覆盖。
5. **Schema/版本协商**：沿用 MIN-39/MIN-46 的 `proxybot_schema_meta`
   （`generation`/`min_reader`/`max_writer`）与事务前向迁移/回滚；不兼容新
   schema 在写入/CA/监听器/discovery 之前拒绝；旧已发布二进制无法追溯强制协商的
   限制保持不变。
6. **旧独立 profile / 迁移策略**：显式 `--data-dir` / `PROXYBOT_DATA_DIR` /
   `PB2_DATA_DIR` 仍是隔离 profile，不自动合并。退休历史目录
   （`~/.proxybot`、macOS `~/Library/Application Support/com.proxybot.app`、
   Windows `%APPDATA%\com.proxybot.app`）若仍含数据，启动时发出非破坏性警告
   （Lite stderr / Desktop Setup profile notice），不导入、不覆盖、不信任其 CA；
   `ca.key` 永不复制，因此不自动把旧独立 profile 提升为正式共享 profile，用户
   只能显式选择旧目录作为隔离 profile，或在停止两端后自行备份/人工迁移。
7. **卸载 / 清理保留**：Lite `proxybot uninstall` 默认保留共享 profile/CA/信任；
   `--purge`/`--yes` 是显式删除产品数据选择，并在删除前检查 OS profile lease：
   若 Lite/Desktop 仍占用（含 Desktop owner），purge 拒绝并保留数据。Desktop
   Preview 卸载脚本只移除 `ProxyBot.app`，不动 profile/CA/抓包数据（既有 D6-J
   门禁覆盖）。

## 1. 实现内容

### Engine（`crates/proxybot-engine`）

- `profile.rs`：`PROFILE_DISCOVERY_VERSION = 2`；
  `ProfileClient`（`Lite`/`Desktop`）、`ProfileMetadata::{client,
  ca_fingerprint_sha256}`、`with_client`/`with_ca_fingerprint`；v1/v2 校验规则
  （v2 允许 Desktop `web=0`/空 `ui_url`、`ca=0`；校验公开指纹为 64 位小写 hex；
  v1 仍严格）；Busy 文案区分占用客户端与 Lite UI；`ProfileMetadata` 仍保持
  `deny_unknown_fields`、原子发布、0600、无 secret 字段。
- `runtime/ca.rs`：`certificate_fingerprint_sha256(&str)`（解析 PEM、DER
  SHA-256、小写 hex）与 `CaMaterial::fingerprint_sha256()`；仅哈希公开证书，
  不解析/暴露私钥；测试覆盖重载一致性与畸形 PEM 拒绝。
- `rules.rs`：规范 `profile_rules_path` / `PROFILE_RULES_FILE = "apps.yaml"`、
  `LEGACY_DESKTOP_RULES_FILE = "rules.yaml"`、`ensure_profile_rules` 非破坏性
  重命名/忽略策略及 `ProfileRulesMigration`；单测覆盖迁移、并存不覆盖。
- `platform.rs`：`legacy_profile_dirs` / `legacy_profile_warnings`（以及可测试
  的 `_for` helper），仅检测历史目录是否含 ProxyBot 数据并返回警告，不写入。
- `lib.rs` 导出新 API。
- 新测试 `crates/proxybot-engine/tests/min92_shared_profile.rs`：
  - 顺序 Lite-like→Desktop-like→Lite-like 共享同一 CA 指纹/证书/私钥字节、
    同一历史行、同一规则；并发第二 owner 取得已验证占用者及公开 CA 指纹；
    Lite/Desktop busy 文案与无 Lite UI 泄漏断言；
  - 无标记旧 DB 经首个 owner 事务迁移后，第二个 owner 看到同一 schema 与历史行；
  - `generation=2` 不兼容 schema 在任何共享 profile 写入/CA/规则创建前被拒绝且
    DB 字节不变；
  - 旧 Desktop `rules/rules.yaml` 迁移到共享 profile。

### Lite（`minimal/`）

- `main.rs`：默认 profile（未显式 `--data-dir`/环境覆盖）启动时输出 legacy 目录
  诚实警告；使用 `ensure_profile_rules` 统一/迁移规则并输出 notice/warning；
  启动后计算并发布公开 CA 指纹到 discovery v2，并 `start` 输出
  `CA SHA-256      <fp>`；仍先拿 OS lease 再检查端口/DB/CA/监听器。
- `maintenance.rs`：`ensure_profile_not_in_use` 在 `--purge` 删除数据前探测
  `ProfileLease::acquire`；Busy 时报告占用客户端（含 pid）并拒绝删除，数据保留。
- `platform.rs` 透传 `legacy_profile_warnings`。
- `minimal/tests/min39_profile.rs`：仅更新 busy 文案断言为
  `ProxyBot Lite 2.2.0`（其余并发/崩溃/端口/损坏 discovery/schema 测试保持通过）。
- 新测试 `minimal/tests/min92_shared_profile.rs`（真实 `proxybot` 进程）：
  - Lite 创建 profile 后 discovery 为 v2 + `client=lite` + CA 指纹与
    `ca.pem`/CLI 输出一致；kill 崩溃后重启复用同一 CA/历史/规则，history 行
    保留；
  - 模拟 Desktop owner（v2 Desktop 元数据 + 公开 CA 指纹）时，并发 Lite 启动
    非零退出、报告 `ProxyBot Desktop`/`PB2_DATA_DIR`、不创建 DB/不绑定端口、
    不改 profile/CA/discovery；
  - 默认 HOME/LOCALAPPDATA 下存在 `~/.proxybot` 旧数据时输出 “legacy ProxyBot
    profile data found / not imported” 警告，创建规范共享 profile，旧目录与
    `ca.key` 原样保留且不信任旧 CA。

### Desktop（`desktop/`）

- `engine_backend.rs`：统一使用 `ensure_profile_rules`（规范 `rules/apps.yaml`，
  记录迁移/忽略 notice）；CA/监听器/engine 就绪后发布 v2 Desktop discovery
  （`client=desktop`、实际绑定的 proxy/transparent 端口、`web=0`、空 `ui_url`、
  实际 CA 页面端口或 0、公开 CA 指纹、schema、capabilities），clean shutdown/
  启动失败时在释放 lease 前清理 discovery；`EngineResources` 保存规范 profile
  路径、CA 指纹和 profile notices；snapshot 的 `ProfileSummary` 新增
  `path`/`ca_fingerprint_sha256`/`notices`（均经脱敏）。
- `bridge.rs` / `guide.rs`：更新 `ProfileSummary` 结构与测试 fixture。
- `components.rs`：Setup 卡片显示 `profile path=... · CA SHA-256=...`，并展示
  profile notices（legacy 警告/规则迁移/忽略）与现有 ownership 信息。
- `desktop/src/tests.rs` 新增 3 个真实引擎测试：
  - Desktop 在 Lite-like 已创建的 profile 上启动：发布 v2 discovery（无假 Web
    URL）、报告同一 profile 路径/CA 指纹、读取同一历史行/规则、不生成
    `rules/rules.yaml`/不改 CA 字节；并发 lease 得到 Desktop occupant + 指纹；
    clean shutdown 清除 discovery；随后 Lite-like Engine 重开仍见同一历史/CA/
    规则；
  - Lite owner 元数据存在时 Desktop 以 typed `profile_busy` 失败并显示
    `ProxyBot Lite` + UI URL，不写 DB/CA/rules/discovery；owner 退出后
    Reconnect 在同一 profile 重连并复用同一 CA 指纹；
  - 旧 `rules/rules.yaml` 迁移到 `rules/apps.yaml` 并在 Setup 显示
    `setup-profile-notice-0`。
- 既有 Desktop 85+8 测试全部保持通过；既有 D6-J uninstall gate 的
  “uninstall 只移除 ProxyBot.app、profile/CA 数据保留” 契约不变。

### 文档

- 新增 `docs/profile-sharing.md`：正式共享目录、共享文件/所有权、并发策略、
  discovery v2、顺序切换/首次运行/崩溃恢复、schema、旧独立 profile 与退休目录、
  卸载保留、隔离测试入口、自动测试映射。
- 更新 `docs/profile-lease-protocol.md`：Lite+Desktop 共享 profile、v2 schema/
  v1 兼容、Busy 客户端文案、出范围（不做只读附着/自动接管）。
- 更新 `README.md`、`README.zh-CN.md`、`minimal/README.md`、`desktop/README.md`、
  `docs/getting-started.md`、`mkdocs.yml`。

## 2. 命令与结果

全部为本地 debug/unit/check/fmt/clippy，未运行 release build/package/tag/发布。

| 命令 | 结果 | 证据 |
| --- | --- | --- |
| `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --test min92_shared_profile` | 4 passed | `docs/status/evidence/min92/engine-min92-integration.txt` |
| `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --test min39_profile` | 7 passed | `engine-min39-integration.txt` |
| `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib profile::` | 9 passed | `engine-profile-unit.txt` |
| `cargo test ... --lib rules::` | 3 passed | `engine-rules-unit.txt` |
| `cargo test ... --lib platform::` | 8 passed | `engine-platform-unit.txt` |
| `cargo test ... --lib runtime::ca::` | 3 passed | `engine-ca-unit.txt` |
| `cargo test --locked --manifest-path minimal/Cargo.toml` | **通过**：lib 46 passed + min39 8 passed + min92 3 passed | `minimal-full-test.txt` |
| `CARGO_INCREMENTAL=0 cargo test --locked --manifest-path desktop/Cargo.toml` | **通过**：bin 85 passed + d5_model_harness 8 passed | `desktop-full-test.txt` |
| `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings` | **通过** | `minimal-clippy.txt` |
| `cargo clippy --locked --all-targets --no-deps --manifest-path desktop/Cargo.toml -- -D warnings` | **通过** | `desktop-clippy.txt` |
| `cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings` | 因未改动文件的两个既有 lint 失败（`proxybot-core/src/contract.rs:131 large_enum_variant`、`proxybot-engine/src/gateway/wireguard_daemon.rs:1365 needless_update`，Rust 1.101）；加 `-A` 允许这两个既有 lint 后 **通过**（覆盖全部本次改动） | `engine-clippy-with-preexisting-allows.txt` |
| `cargo fmt --manifest-path crates/Cargo.toml --check` / `desktop` | **通过** | `fmt-checks.txt` |
| `rustfmt --edition 2021 --check` 本次改动的 minimal 文件 | **通过**；`minimal/src/main.rs` 仅剩既有 rustfmt drift（模块顺序/端口 helper/gateway 状态换行，未新增 drift） | `fmt-checks.txt` |
| `cargo test --locked --manifest-path crates/Cargo.toml`（完整 lib） | 193 passed / 6 failed：6 个均为既有 gateway/全局 lease 测试，被宿主上另一进程持有的全局 Gateway lease（`WireGuard owner wireguard-transport`, pid 43680）及 ps 时序阻断，与 MIN-92 改动无关；`--lib -- --skip gateway::` 57 passed/0 failed | `engine-full-lib-env-gateway-lease.txt`、`engine-lib-skip-gateway.txt` |

说明：完整 `crates` 测试环境冲突发生在共享宿主上，其他 agent 持有全局
Gateway 后端 lease；未杀进程/未改其状态。所有 MIN-92 相关 engine/minimal/
desktop 测试与完整 minimal/desktop 套件均通过。

## 3. 未覆盖风险与诚实边界

- **未做真实手机验收**：本会话按约束不操作手机/ADB、不碰正式用户 profile；
  已自动验证 Lite 创建 CA 后 Desktop/重启复用同一 `ca.pem`/`ca.key` 字节与
  同一公开 SHA-256 指纹（因果上手机已信任的同一 CA 无需重装），但没有本轮
  物理 Xiaomi/iPhone 受信任 HTTPS 真机证据。
- **未做 release 构建/打包/发布**：按 CI-only 策略未运行 `cargo build --release`
  或任何 package/install/tag；已发布旧二进制不会读取 v2 discovery 的全部字段
  （会安全地按 generic busy 拒绝），且无法追溯强制 schema 协商，详见
  `docs/profile-lease-protocol.md`。
- **真正跨二进制并发启动的现场执行**：自动测试用真实 Lite 进程 vs 模拟
  Desktop v2 owner、Desktop 真实 `EngineBackend` vs 模拟 Lite owner 及
  engine OS 锁竞争覆盖；完整 Desktop 原生窗口进程与 Lite 同时启动的现场
  双二进制门禁未在本会话执行（Desktop 测试使用真实引擎的 headless Rune
  runtime）。语义由同一 `ProfileLease` OS 锁保证。
- **旧独立 profile 不自动迁移**：显式隔离目录继续工作；退休目录只警告不导入，
  `ca.key` 不复制；若用户希望沿用旧独立 profile，需要显式选择该目录作为隔离
  profile 或人工备份/移动，详见 `docs/profile-sharing.md`。
- **Rust 1.101 既有 lint/fmt 漂移**：未改动 `proxybot-core/src/contract.rs`、
  `proxybot-engine/src/gateway/wireguard_daemon.rs` 的既有 clippy lint 与
  `minimal/src/main.rs` 既有 rustfmt drift；未为本任务顺带修改。
- **Gateway 全局 lease 环境冲突**：完整 crates lib 的 6 个 gateway 测试被宿主
  另一进程持有的全局 lease 阻断；未操作/终止该进程，相关改动未触及 gateway
  逻辑，跳过 gateway 后 engine lib 57/57 通过。

## 4. Linear 建议与证据路径

- **未修改 Linear**（按用户要求）。建议：待 PR 评审/合并后，将 MIN-92 标为
  **Done**（若监督要求先合并再置终态，则合并前保持 **In Progress**），并在
  Linear 附本报告与证据目录
  `docs/status/evidence/min92/`（测试/clippy/fmt 日志清单与校验和）。
- 证据：
  - `docs/status/evidence/min92/engine-min92-integration.txt`
  - `docs/status/evidence/min92/engine-min39-integration.txt`
  - `docs/status/evidence/min92/engine-profile-unit.txt`
  - `docs/status/evidence/min92/engine-rules-unit.txt`
  - `docs/status/evidence/min92/engine-platform-unit.txt`
  - `docs/status/evidence/min92/engine-ca-unit.txt`
  - `docs/status/evidence/min92/engine-lib-skip-gateway.txt`
  - `docs/status/evidence/min92/engine-full-lib-env-gateway-lease.txt`
  - `docs/status/evidence/min92/minimal-full-test.txt`
  - `docs/status/evidence/min92/desktop-full-test.txt`
  - `docs/status/evidence/min92/minimal-clippy.txt`
  - `docs/status/evidence/min92/desktop-clippy.txt`
  - `docs/status/evidence/min92/engine-clippy-with-preexisting-allows.txt`
  - `docs/status/evidence/min92/fmt-checks.txt`
