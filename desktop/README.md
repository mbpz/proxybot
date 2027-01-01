# ProxyBot native desktop shell (PB2-D3 / MIN-34)

**Status: D3 entry gate + modular production shell with real
`proxybot-engine`/`proxybot-core` integration; accepted and merged into `main`
by `0c226eef4e8cb6cedb04b90537a53bca9dc74b6b` after independent supervisor
review (desktop 26/26, engine 174 + contract suites, minimal 43 + 8,
clippy/fmt and evidence verification).**
It remains isolated from the shipping `minimal/` application: no Rune dependency,
source or build flag enters the Lite CLI, and `minimal/` is unchanged. The fixed
Rune pin URL/rev/features (`fe9b5cfd5409a32d66958d3ecad4645197ae2c75`) is
unchanged; per supervisor review, `desktop/Cargo.toml` and `Cargo.git.toml` now
include allowed local path dependencies `proxybot-core`/`proxybot-engine`,
`Cargo.lock` was regenerated offline (307 packages, 50 Rune git packages, 3 local
path packages), and `rune-pin.json` lock hash was refreshed. D4/D5 complete
Traffic/Devices/Gateway/Setup controls remain out of scope; D3 leaves typed
contracts and placeholders.

Protocol/bridge/redaction/budget/limits: [`docs/desktop-shell-contract.md`](../docs/desktop-shell-contract.md).
Decision record: [ADR-0019](../docs/adr/0019-rune-native-ui-feasibility.md).

## 用户产品化（MIN-94..99）

主界面按用户任务组织，而不是按引擎模块：

- 主导航：**首页 / 设备 / 网络活动 / 规则 / 设置**；**高级诊断**按需进入（`nav-advanced`），
  保留 doctor、lease、flow counters、peer 管理、脱敏诊断复制与 profile 技术信息。
- 首页：目标选择（调试网页/App 请求、接入不读取代理的 App/整台设备、跨网络接入设备代理）→
  `product::select_mode` 自动决定 HTTP 代理 / 局域网透明网关 / WireGuard → 四步向导 →
  显式测试连接 → 一键停止并恢复。状态机与用户文案见
  [`docs/product/desktop-user-product-contract.md`](../docs/product/desktop-user-product-contract.md)。
- `StopService` 通过真实 bridge 请求停止监听器/网关并恢复网络状态；只有收到后端
  `ConnectionState::Disconnected` 后才显示“已停止”，失败映射为“部分可用/需要修复”，不产生乐观成功。
- 四步向导（`desktop/src/wizard.rs`）：准备证书/连接配置 → 设置设备 → 测试连接 → 停止并恢复；
  支持暂停/继续/返回/重试，非秘密进度持久化到 `<data_dir>/wizard.json`，重启后可恢复。
- 规则页（`desktop/src/rules_presets.rs`）：阻断 QUIC（仅局域网透明网关可切换，WireGuard 固定阻断）、
  设备归属范围（引擎能力；界面暂不提供选择器）、应用标签归类（仅标签，不改路由）、
  仅记录元数据（真实捕获开关，新请求即时生效）。不支持的预设不会显示为可开启。
- 内置运行时（`desktop/src/bundled_runtime.rs` + MIN-96 CI 打包）：安装包自带
  `Contents/Resources/bin/proxybot`、`bin/sing-box` 与 `runtime-manifest.json` 并逐项校验
  版本/架构/sha256/可执行权限；缺失或损坏统一提示“安装不完整，需要修复安装”。
- 后台服务（`desktop/src/host_service.rs`）：应用托管的授权/安装/升级/停止/恢复/卸载状态机与
  LaunchDaemon 计划；真实系统授权桥接在当前构建中如实返回 BLOCKED，不伪造成功。

自动化：`cargo test --locked --manifest-path desktop/Cargo.toml` 覆盖产品状态机、模式选择、
三条向导、真实停止路径、规则预设、设备用户文案与 headless Rune 流程。最终工件验收记录见
[`docs/product/desktop-acceptance.md`](../docs/product/desktop-acceptance.md)（当前为 BLOCKED，
需 CI 工件与外部签名/真机门禁）。

## 应用内使用指南（使用指南 / 开始使用）

从 MIN-54 起，Desktop 不再要求用户去 README 找用法：应用内提供显著的中文
**“使用指南”**，并动态读取当前真实局域网 IP、HTTP 代理端口、CA 页面地址/状态、
连接与 Gateway 状态（不会伪造未监听的地址）。

- **入口：** 顶栏始终有醒目的 **使用指南** 按钮（所有页面可见）；首次打开
  Traffic 时显示非遮挡的 **开始使用** 卡片（可“收起”，收起后顶栏入口仍在）；
  Setup 与 Gateway 页面顶部也有醒目的 **打开使用指南** 入口。
- **不遮挡核心操作：** 指南默认只在页面内显示紧凑入口卡片；点击后才打开可滚动
  指南面板，面板可用“关闭指南”或 Esc 关闭，关闭后 Traffic/Devices/Gateway/
  Setup 及顶栏/侧栏操作保持可用；窄窗口下指南面板自适应宽度并换行/滚动。
- **指南内容（中文简洁步骤，符合 MIN-64 ADR-0021；与 Lite Setup 的 4 步顺序一致）：**
  1. **默认推荐普通模式（只通过 Wi‑Fi 设置）：** ① **公开 CA**（扫码打开公开 CA 页面 →
     下载 `ca.crt` → 手动安装并信任）→ ② **设置手机 Wi‑Fi**（手机与 Mac 同一 Wi-Fi；
     只在 Wi‑Fi 设置里手动填 HTTP 代理，应用内动态显示真实 IP/端口；TUN/VPN/198.18
     不会作为手机地址）→ ③ **验证**（在 Traffic 查看请求/详情与 TLS）→ ④ **清理并恢复**
     （手机 Wi‑Fi 代理恢复关闭/自动并移除 `ProxyBot Local CA`，Mac 停止捕获或退出；
     MIUI 旧代理缓存需重启手机）。普通流程 **不需要安装 WireGuard 客户端或 VPN**。
     若公开 CA 页面未由后端真实绑定，二维码会如实显示不可用并给出 Setup 显示/复制证书的
     临时 fallback；二维码不包含也不要求分享 `ca.key`/私钥。Android 用户 CA 差异、
     `--cacert` 排查边界与清理见下方“Android HTTPS / 用户 CA 说明”。Desktop 公开 CA
     页面与 Lite 公开 CA 页面保持相同的 4 步名称、顺序和清理提示。
  2. **普通网关（Wi‑Fi-only）：只支持 SingBox 透明网关（macOS Beta）：** 同样按
     ① **公开 CA** → ② **设置手机 Wi‑Fi**（只通过 Wi‑Fi 设置接入）→ ③ **验证** →
     ④ **清理并恢复** 显示；手机
     只在 Wi‑Fi 设置里接入——Xiaomi/MIUI Android 13 实测进入 Wi‑Fi 详情 → IP 设置 →
     静态，填同网段且未被占用的手机 IP、把“路由器/网关”设为 Mac 的 LAN IP、DNS 填原
     路由器/DHCP 下发的值、HTTP 代理设为关闭、VPN 关闭（其他 Android 菜单可能不同；
     手机侧无需 root/ADB，也不需要改路由器）；测试后把 IP 设置改回 DHCP/自动并确认
     联网恢复；显式 HTTP 代理只需手动代理并保持 DHCP/自动；
     需要 macOS root/管理员权限与 TUN/pf；GPL-3.0 sing-box（未修改，`with_gvisor`
     基线）自 MIN-96 起由 Desktop 安装包内置并校验（无需再安装外部程序或设置环境
     变量），Desktop **不自提权**。Gateway 页普通 Wi‑Fi-only 卡片显示前提与可用性
     状态（缺 root、内置运行时缺失/损坏显示“安装不完整，需要修复安装”、TUN/pf、
     lease、本地代理或状态未知/错误时不是 ready）；不可用/
     未知时回退到第 1 节 HTTP 代理 + 公开 CA 二维码。普通用户流程仍不需要 WireGuard
     客户端或 VPN。
  3. **高级/开发者 opt-in：WireGuard RC（不属于普通 Wi‑Fi-only 网关主流程）：**
     需要手机安装 WireGuard 客户端、导入 peer 配置/QR 并启用 VPN；不能只靠手机
     Wi‑Fi 网关/HTTP 代理设置完成。WireGuard RC opt-in 本身不需要管理员权限
     （无需 root/TUN/pf/sing-box），但仅作为明确 opt-in 保留；普通用户不要选择，
     也不要把它当作普通网关。物理 WireGuard 矩阵未完成、不声称真机验收。
  4. **页面说明与安全：** Traffic / Devices / Gateway / Setup 各自用途；敏感信息
     （ca.key、抓包内容、peer 配置/QR、Token）安全；停止/卸载（默认不删 profile/CA/
     抓包数据）；最低排障（无流量、公开 CA 二维码/页面、TLS/证书固定、普通网关前提、
     profile busy）。
- **公开 CA 二维码边界（MIN-66 / 依赖 MIN-65）：** Setup 与指南的二维码 payload
  统一为后端真实绑定后报告的公开 CA **页面** URL `ca_page_url`
  （`http://<LAN>:<ca_port>/`），手机扫码先打开页面，再点页面上的下载按钮获取
  `ca.crt` 并手动安装；**不编码 `/ca.crt` 直链**，也不在只有 `ca_port` 或空 URL 时
  凭空构造二维码/URL。二维码只含公开 CA 页面地址，不包含 `ca.key`、WireGuard/
  peer 私钥或 handoff secret。若没有可达 LAN、`ca_port=0`、绑定失败或后端未报告
  真实 URL，Setup/指南会诚实显示“公开 CA 二维码暂不可用”的原因。
- 实现与界面/模型测试、真实 arm64 截图/树证据报告见
  [`docs/status/2026-12-27-min54-desktop-guide.md`](../docs/status/2026-12-27-min54-desktop-guide.md)。

## LAN 地址选择、手动覆盖与诊断（MIN-60 / MIN-61）

Engine 的 LAN 选择不再使用“UDP connect 默认路由”猜地址：它枚举真实接口，
排除 loopback、link-local、TUN/VPN/虚拟接口以及 `198.18.0.0/15` benchmark
地址，优先选择的物理 Wi-Fi/以太网私网 IPv4（多个候选按默认路由物理接口、
Wi-Fi/有线/其他物理、接口名与 IP 确定性排序）。在同时存在 Clash TUN
`198.18.0.1` 与 Wi-Fi `192.168.3.207` 的真实 Mac 上，选择结果为 Wi-Fi
`192.168.3.207`，详见
[`docs/status/2026-12-27-min57-lan-ui.md`](../docs/status/2026-12-27-min57-lan-ui.md)。

- **同源展示：** Setup 页面、Traffic 首次打开“开始使用”卡片和应用内使用指南
  都使用同一份经过验证的 LAN 地址；公开 CA 页面/二维码只在后端真实绑定后报告的
  `SetupInfo.ca_page_url`（MIN-65）上展示，不再只凭 `ca_port` 构造 URL。若后端
  未报告真实绑定 URL 或 `ca_port=0`，Setup/指南会诚实显示“公开 CA 二维码暂不可用”
  并引导到 Setup 的“显示 CA 证书/复制 CA 证书”与隔空投送/系统文件传送（只传
  公开 CA 证书 `ca.crt`，绝不传 `ca.key`）。
- **无候选诚实回退：** 如果主机只有 TUN/VPN/回环/链路本地地址或没有可用私网
  IPv4，Setup 会显示“未检测到可用局域网地址”并给出 `setup-lan-hint`；Traffic
  与指南显示同样的无 LAN 提示，不会把 `198.18.0.1`、`127.0.0.1` 或
  `169.254.x.x` 当手机地址；CA URL 为空而不是生成打不开的 `http://:port/`。
- **手动覆盖：** 需要显式指定时，在启动 Desktop 前设置环境变量
  `PROXYBOT_LAN_IP=<本机局域网 IP>`（例如 `PROXYBOT_LAN_IP=192.168.3.207`）。
  合法的非回环/非链路本地/非 `198.18.0.0/15` IPv4 覆盖优先于自动选择；空值、
  非法值、回环/链路本地/`198.18.0.1` 会被忽略并回退自动选择。覆盖不会扩大
  监听面或改 TLS；它只改变展示给设备/指南的 LAN 地址。
- **诊断：** Setup 的 `platform/proxy/transparent/web/ca/lan` 摘要、无 LAN 时的
  `setup-lan-hint` / `d5-ca-lan-hint`、CA 卡片摘要与应用内指南动态状态可用于
  判断当前真实地址/端口/CA URL；不要把真实抓包内容/`ca.key` 放入诊断。
- **边界：** 本项不修改 `desktop/src/engine_backend.rs`、TLS 或监听范围；真实
  Xiaomi 10 的最终真机验证在监督层/后续会话执行，本项只提供真实 arm64 二进制的
  UI 截图/树证据（loopback 绑定、真实 Engine SetupInfo 的 Wi-Fi 地址）。

## Android HTTPS / 用户 CA 说明（MIN-62）

应用内“使用指南”的 HTTP 步骤新增 `guide-android-ca-note`（首次打开的紧凑
“开始使用”卡片保持核心步骤与可见性不变），并同步到根 README/README.zh-CN.md：

- 在应用内 Setup/使用指南查看**公开 CA 二维码**，手机扫码先打开公开 CA 页面 →
  点击下载 `ca.crt` → 手动安装。ProxyBot CA 以 Android **用户 CA**安装：无需
  root，当前 Preview 不会自动安装为系统根 CA；Xiaomi/MIUI Android 13 实测路径：
  **设置 → 安全 → 更多安全设置 → 加密与凭据 → 安装证书 → CA 证书**，在
  **受信任的凭据 → 用户** 中确认出现 `ProxyBot Local CA`（其他厂商菜单名称可能不同）。
- **用户 CA 只对愿意信任它的客户端生效：** 支持用户 CA 的应用（如 Chrome）可
  完成 HTTPS 抓包；小米/MIUI 自带浏览器、部分 OEM 浏览器、系统工具（包括无参数
  的 `curl`）与证书固定 App 可能仍提示“并非来自可信的授权中心”、告警、失败，
  或只在 Traffic 留下 TLS 尝试；这不等于 CA 未安装。
- **`curl --cacert <ca.crt>` 仅用于排查：** 它只为该命令显式信任该文件（可能
  看到 `http=200`、`ssl_verify=0`），不代表浏览器/系统信任库已信任；无参数
  系统 curl 退出 60 是常见现象。
- 不要关闭或忽略安全警告，也不要 root 手机绕过告警；应用拒绝用户 CA 时改用
  支持用户 CA 的客户端或为固定证书应用配置 passthrough。
- **清理：** 在 信任的凭据 → 用户 中移除 `ProxyBot Local CA`，把设备 Wi-Fi HTTP
  代理恢复为“关闭/自动”，再停止/退出 Mac 上的 ProxyBot（及 Gateway 会话）。
  **MIUI 旧代理缓存：** 若已恢复 Wi-Fi 代理为“无/关闭”但 Xiaomi/MIUI 仍把网络验证
  或流量发往旧代理（仅切换 Wi-Fi 可能无效），请重启手机清除缓存代理后再确认恢复。
- **Xiaomi 10 / Android 13 实测：** `ProxyBot Local CA` 在 信任的凭据 → 用户
  可见；`curl --cacert` 返回 `http=200`、`ssl_verify=0`；Desktop Traffic 记录到
  `protocol=https status=200`；小米自带浏览器仍告警“并非来自可信的授权中心”，
  无参数系统 curl 退出 60。历史记录见
  [`docs/status/2026-12-26-physical-android-phone-validation.md`](../docs/status/2026-12-26-physical-android-phone-validation.md)，
  MIN-62 报告/arm64 gate 证据见
  [`docs/status/2026-12-27-min57-android-ca-guide.md`](../docs/status/2026-12-27-min57-android-ca-guide.md)。
## 公开 CA 二维码与 Wi‑Fi-only 网关分级（MIN-66 / ADR-0021）

本项按 MIN-64 ADR-0021 收口 Desktop UI/guide（不改 engine CA 服务/engine_backend
与 Lite 文件；MIN-65 负责后端真实 CA HTTP 绑定）：

- **公开 CA 二维码模型：** 新增 `desktop/src/ca_qr.rs`，统一生成 Setup 与指南共用
  的公开 CA 二维码/文案；二维码只编码后端 `SetupInfo.ca_page_url`（真实绑定后的
  `http://<LAN>:<ca_port>/`），流程为“扫码先打开页面 → 点击下载 `ca.crt` → 手动
  安装”，不编码 `/ca.crt` 直链，不包含任何 secret，也不从 `ca_port` 单独臆造 URL。
- **Setup/Guide QR UI：** Setup CA 卡片与使用指南 HTTP 步骤显示真实可扫描二维码
  （Rune `Pixels` 位图，4-module quiet zone、黑白高对比、Nearest 缩放）；不可用
  时显示明确原因与 Setup 显示/复制证书 fallback；首次打开紧凑“开始使用”卡片保持
  核心步骤可见。
- **Gateway UI 分级：** Gateway 页将普通 Wi‑Fi-only 网关（SingBox 透明网关）放在
  前面，明确列出手机仅设 Wi‑Fi（Xiaomi/MIUI Android 13 实测：Wi‑Fi 详情 → IP 设置 →
  静态，填同网段手机 IP、路由器/网关 = Mac LAN IP、DNS = 原路由器/DHCP 下发值，
  HTTP 代理关闭、VPN 关闭，测后恢复 DHCP/自动），以及
  macOS root/TUN/pf + 内置 GPL-3.0 sing-box 运行时（随安装包提供并在启动前校验）、
  Desktop 不自提权的前提和
  UNKNOWN/BLOCKED/available 状态，并提供回退 HTTP 代理；WireGuard 移入独立的
  “高级/开发者 opt-in” 卡片并明确需要 WireGuard 客户端/配置/VPN，不能只靠 Wi‑Fi
  设置接入。Setup 的 WireGuard peers 卡片同步标注高级 opt-in 边界。
- **证据/报告：** 真实 arm64 gate 截图/树与测试见
  [`docs/status/2026-12-27-min66-public-ca-qr.md`](../docs/status/2026-12-27-min66-public-ca-qr.md)。

## Desktop compatibility doctor 查询与 Gateway 卡片（MIN-69）

MIN-69 在 Desktop 的 typed backend/bridge 暴露只读 engine
`compatibility_doctor`（singbox / wireguard），Gateway 卡片显示与引擎/CLI 同源的
overall 与逐项状态；不启动/停止、不提权、不输出 secret：

- **纯模型（`desktop/src/doctor.rs`）：** `GatewayDoctorReport` /
  `GatewayDoctorCheck` / `GatewayDoctorStatus`（`INFO/OK/WARN/UNKNOWN/BLOCKED`，
  与 engine doctor 标签一致）；`is_ready()` 仅在 overall=OK 且无
  blocked/warning/unknown 检查时为 true；`availability_text` 对 blocked/warning/
  unknown/查询失败/未获取均显示“未就绪/UNKNOWN”并指向 HTTP 代理回退，不会用
  ready/OK 表示非就绪状态；逐项 `render_line` 保留 status/title/id/detail/hint。
- **只读 backend（`desktop/src/engine_backend.rs::d5_gateway_doctor`）：**
  macOS 下调用 `proxybot_engine::gateway::doctor::compatibility_doctor`；请求带
  explicit transport、profile 专属 `<data-dir>/wireguard/peers.json` 与已校验的
  内置 sing-box 路径（仅 stat/read-only，不执行、不启停、不提权；内置运行时缺失
  或损坏时返回“安装不完整，需要修复安装”，普通路径不查询外部 `PATH`/环境变量）；
  报告字段经 `redact_text` 脱敏后映射，不包含私钥/token；非 macOS 返回明确错误。
- **typed bridge（`desktop/src/d5_bridge.rs` / `bridge.rs`）：**
  `BridgeCommand::D5GatewayDoctor(TransportId)`、
  `D5BridgeEvent::GatewayDoctor(D5GatewayDoctorResponse)`；worker/bridge task 走
  独立 typed reply/event，失败以 honest error 事件返回，由 `AppState` 清除该
  transport 的旧报告并显示失败（不会沿用上次 ready 状态）。
- **Gateway 卡片（`desktop/src/components.rs`）：** 普通 Wi‑Fi-only SingBox 卡片
  显示 `gateway-wifi-doctor-overall`、可滚动的 `gateway-wifi-doctor-check-*`
  逐项状态、可用性文案与 HTTP 代理回退；高级 WireGuard 卡片显示
  `gateway-wireguard-doctor-overall` / `gateway-wireguard-doctor-check-*` 及
  回退说明。刷新按钮同时请求状态和两个 doctor；路由进入 Gateway / 控制操作后
  也会刷新。blocked/warning/unknown/失败时不显示 ready/OK。
- **证据/报告：** 定向测试、真实 arm64 gate 截图/树与 MANIFEST 见
  [`docs/status/2026-12-27-min69-desktop-doctor.md`](../docs/status/2026-12-27-min69-desktop-doctor.md)。

## Open-source community Preview (MIN-38 D6-L)

The project owner has decided that the current Desktop edition is an open-source
community edition, offered as a downloadable/installable **unsigned Preview**.
It is **not submitted to the App Store**. The community Preview does not require
Apple Developer ID credentials and makes no Apple signing, notarization,
stapling, Gatekeeper-acceptance or Apple-trust claim. Strict/commercial mode
keeps the strict `--require-clear` license gate and the optional D6-K signed
dry-run; no stable/GA claim is made here.

### Download, verify and install an unsigned Preview

1. Open the GitHub Releases page for ProxyBot and select a published
   `desktop-vX.Y.Z-preview.N` **pre-release** (this document does not create a
   tag or Release).
2. Download
   `proxybot-desktop-X.Y.Z-preview-macos-arm64.tar.gz`,
   `proxybot-desktop-X.Y.Z-preview-macos-arm64.tar.gz.sha256`,
   `release-manifest.json`, `THIRD_PARTY_INVENTORY.json`,
   `THIRD_PARTY_SBOM.cdx.json`, `THIRD_PARTY_NOTICES.md`,
   `THIRD_PARTY_LICENSES.md`, `RELEASE-STATUS.txt` and the `licenses/` directory
   from that Release.
3. Verify the download before extracting:

   ```bash
   shasum -a 256 -c proxybot-desktop-X.Y.Z-preview-macos-arm64.tar.gz.sha256
   ```

4. Extract the archive and read `RELEASE-STATUS.txt`, the notices/licenses and
   the SBOM:

   ```bash
   tar -xzf proxybot-desktop-X.Y.Z-preview-macos-arm64.tar.gz
   ```

5. Run `ProxyBot.app` from the extracted folder, or move it to `/Applications`.
   Because the community Preview is **unsigned and not notarized**, macOS
   Gatekeeper may block or warn on first launch. If you choose to proceed after
   reviewing the source, checksum and notices, use Finder's explicit Open
   confirmation or System Settings > Privacy & Security's "Open Anyway". This
   is a user decision on an unsigned build, not a claim that Gatekeeper or
   Apple trusts it. If you are not comfortable with that, build from source
   below.
6. To remove it, move `ProxyBot.app` to the Trash and remove the Desktop
   profile/data directory you configured only if you explicitly want to delete
   product data: the default is the shared Lite/Desktop product profile
   (`~/Library/Application Support/ProxyBot` on macOS,
   `%LOCALAPPDATA%\ProxyBot` on Windows), not a Desktop-only directory. Moving
   the app to the Trash / uninstalling removes only `ProxyBot.app` and keeps the
   shared profile, CA, history and rules for Lite and Desktop. See
   [shared profile policy](../docs/profile-sharing.md).

### Shared profile and CA with Lite (MIN-92)

Desktop defaults to the same platform product profile as Lite and therefore
shares one CA (`ca.pem`/`ca.key`), history SQLite, canonical `rules/apps.yaml`,
passthrough and Gateway/WireGuard state. Stop one client, start the other: the
same CA fingerprint/history/rules are reused and a phone that trusted the CA
does not reinstall it. Desktop publishes non-sensitive `profile.json` discovery
v2 (`client: desktop`, `web: 0`, empty `ui_url`, public CA SHA-256 fingerprint,
schema and ports) after CA/listeners are ready and removes it on clean shutdown.
Concurrent startup is exclusive single-writer: if Lite owns the profile,
Desktop surfaces typed `profile_busy` with the Lite client/UI URL and makes no
DB/CA/listener writes; if Desktop owns it, Lite names `ProxyBot Desktop`.
Desktop's Reconnect retries the same configured profile after the owner stops;
there is no read-only attach or automatic takeover. Setup shows
`profile path=... · CA SHA-256=...` and profile notices. Legacy Desktop
`rules/rules.yaml` is renamed to the canonical `rules/apps.yaml` only when the
canonical file is absent; if both exist Desktop uses `apps.yaml`, leaves the
legacy file untouched and shows a notice. Old isolated/retired profiles are
never imported/merged or trusted automatically and `ca.key` is never copied.
`PB2_DATA_DIR` / `PROXYBOT_DATA_DIR` remain explicit isolated test overrides.
See [shared profile, migration and uninstall policy](../docs/profile-sharing.md).

### Gateway control and bundled CLI sidecar (MIN-53)

Previews built from MIN-53 include the arm64 minimal ProxyBot CLI at
`ProxyBot.app/Contents/Resources/bin/proxybot`. Since MIN-96 Gateway control
resolves **only** the validated bundled sidecar relative to the app executable
(no `PROXYBOT_GATEWAY_HOST_PROGRAM`/`PROXYBOT_SINGBOX_*`/`PATH` lookup on the
ordinary Desktop path). A development build without the packaged
`Contents/Resources` runtime reports “安装不完整，需要修复安装”. Explicit
`RuntimeOverrides` exist only for test fake backends, never for settings/UI.

- **WireGuard (Release Candidate, opt-in):** Start/Stop invoke the bundled CLI.
  Start requires a peer configured in Setup (or with `gateway peer add`);
  without peer state the UI shows the real peer-state error. The WireGuard
  daemon is detached by design, so closing the UI after Start does not stop it:
  use Stop to terminate it and clean its state and handoff key.
- **SingBox Beta compatibility:** the Desktop app does not self-elevate. Since
  MIN-96 it bundles unmodified sing-box `1.14.4` (GPL-3.0-only, upstream tag
  `v1.14.4`, commit `c005f35300ce76427dc285481ec5695f5b179cd2`, tags
  `with_gvisor,with_quic`) at `ProxyBot.app/Contents/Resources/bin/sing-box`
  and validates manifest/SHA-256/arch/version/revision/build tags/license
  before Gateway start. A non-root Start shows the administrator-authorization
  message. Missing/tampered runtime components map to “安装不完整，需要修复安装”
  rather than asking the user to install/find an external sing-box. Root/TUN/pf
  and real-device acceptance are still not claimed here.

The packager records the sidecar path/kind/bytes/SHA-256/executable metadata in
`release-manifest.json`, preserves mode `0755` in the archive and includes the
file in the ad-hoc bundle signature. The release verifier and community policy
reject missing, non-executable, wrong-architecture, hash/bytes-mismatched or
fixture-only sidecars in production. See
[`docs/desktop-release-notes.md`](../docs/desktop-release-notes.md) and the
MIN-53 report/evidence for the real packaged arm64 app results.

### Bundled runtime manifest, GPL-3.0 materials and source offer (MIN-96)

The Preview bundle now contains `bin/sing-box`,
`runtime/bundled-runtime.manifest.json` (per component name/kind/version/
revision/buildTags/arch/sha256/bytes/path/executable/license) and
`licenses/SING-BOX-GPL-3.0.txt`, `SING-BOX-NOTICES.md` and
`SING-BOX-SOURCE-OFFER.md`. The packager requires
`--singbox-program`, `--runtime-manifest` and `--singbox-source-archive`
(in addition to `--gateway-host-program`), records component
versions/hashes/architecture/licenses and the GPL corresponding-source archive
(`sing-box-1.14.4-source.tar.gz`, published next to the app archive, not
inside it) in `release-manifest.json`, and fails closed when any component,
manifest, license or source material is missing or tampered. The source pin
is `desktop/runtime/bundled-runtime.pin.json`; the checker/generator is
`desktop/scripts/check_bundled_runtime.py`; the runtime validator is
`desktop/src/bundled_runtime.rs`.

**Legal status:** GPL-3.0 license/source materials are prepared, but qualified
legal review of the distribution path is **BLOCKED** and not claimed; see
[`docs/legal/sing-box.md`](../docs/legal/sing-box.md) and
[`docs/desktop-release-contract.md`](../docs/desktop-release-contract.md).

### Build from source (alternative)

The community edition can be built without Apple credentials on macOS arm64:

```bash
git clone https://github.com/mbpz/proxybot.git
cd proxybot
git checkout <release-commit-or-tag>
cargo build --release --locked \
  --target aarch64-apple-darwin --manifest-path desktop/Cargo.toml
# binary: desktop/target/aarch64-apple-darwin/release/proxybot-desktop-spike
cargo build --release --locked --target aarch64-apple-darwin \
  --manifest-path minimal/Cargo.toml --target-dir desktop/target
# Gateway CLI sidecar: desktop/target/aarch64-apple-darwin/release/proxybot
```

MIN-96 manual packaging additionally requires a pinned arm64 sing-box
`1.14.4` built from upstream tag `v1.14.4`/commit `c005f353…` with
`with_gvisor,with_quic`, generated via
`python3 desktop/scripts/check_bundled_runtime.py generate ...`, plus the
corresponding-source tarball `sing-box-1.14.4-source.tar.gz`; pass them as
`--singbox-program`, `--runtime-manifest` and `--singbox-source-archive` along
with `--gateway-host-program`. Release builds/packaging remain CI-only.

This requires Rust and the macOS command-line tools. A source build is not a
Developer ID signed/notarized app bundle either; the same unsigned/not-notarized
limitations apply. The packaged unsigned Preview can also be reproduced with
the release package/verification scripts documented in
[`docs/desktop-release-contract.md`](../docs/desktop-release-contract.md).
When packaging manually, pass
`--gateway-host-program desktop/target/aarch64-apple-darwin/release/proxybot`
to the packager. The published `preview.3` predates this sidecar; a new Preview
tag/Release is a separate owner action and is not created by this document.

### License/notice policy for the community edition

The community release is **notice-preserved, not a license-clearance rewrite**.
`rune-a11y@0.0.1` remains `UNKNOWN` (its AccessKit/Chromium/kurbo provenance is
not fully verifiable); it is not reclassified as traceable and no combined SPDX
expression or legal conclusion is invented. The owner-approved, hash-fixed
policy `.github/scripts/desktop_community_release_policy.json` permits this one
UNKNOWN for the unsigned community Preview only when the release includes and
verifies:

- the pinned AccessKit MIT/Apache/Chromium license texts;
- the pinned kurbo MIT/Apache license texts;
- the `RUNE-A11Y-THIRD_PARTY_NOTICES.md` notice and Rune root notice/license
  copies;
- registry notices/license texts and `THIRD_PARTY_SBOM.cdx.json` / inventory.

The Preview workflow invokes the strict `--require-clear` gate together with
the explicit `--community-release-policy` and verifies the packaged archive
with `desktop_community_release_policy.py verify-artifact`. Strict/commercial
invocation (`--require-clear` without that policy) still fails closed while any
UNKNOWN exists; the policy is not a substitute for legal clearance or a legal
opinion. See [`docs/desktop-release-notes.md`](../docs/desktop-release-notes.md)
and [`docs/desktop-release-contract.md`](../docs/desktop-release-contract.md).

## D4 Traffic shell (MIN-37 / PB2-D4 — accepted on main)

Implemented on branch `claude/pb2-d4-traffic` (based on `main@c6b9b2f`, merged
`main@aa7a468` before final validation) and accepted into `main` at `528afb3`.
The Traffic page is implemented on the
D3 real-engine typed bridge: bounded filter/pagination `Query::ListRequests`
with `ListFilter`/`PageCursor`, on-demand `RequestDetail`/`TlsHosts`/`WsHosts`/
`WsFrames`, typed `ClearCaptures`, coalesced live worker event batches with
explicit pause/freeze wording and gap markers, bounded detail cache/body
truncation with sensitive cleanup, and explicit user-triggered HAR/cURL export
boundaries. See [`docs/desktop-traffic-contract.md`](../docs/desktop-traffic-contract.md)
and [`docs/status/2026-12-27-min37-pb2-d4-traffic.md`](../docs/status/2026-12-27-min37-pb2-d4-traffic.md).
D4 scripts: `desktop/scripts/d4-traffic-gate.sh`, `d4-traffic-script.json`,
`d4-bench-script.json`, `traffic-bench.py`; 100k history + continuous proxy
events benchmark evidence is under `docs/status/evidence/min37/`. Core/engine
gaps (`ListFilter` path-only, `RequestSummary` error, no capture pause API) are
recorded in the contract without editing crates/core/engine or D5 files.

## Real engine backend (supervisor review follow-up)

- Production `AppState::default/new` always constructs
  `desktop/src/engine_backend.rs::EngineBackend`; `MockEngineBackend` and custom
  failure backends are `cfg(test)`-only for deterministic queue/redaction tests.
- `EngineBackend` runs on a dedicated blocking `pb2-engine-backend` worker owned
  by the Tokio bridge; UI `view`/`poll` never opens SQLite/TLS/sockets or large
  files. `AppConfig` injects explicit `data_dir`/proxy/transparent/web/ca ports
  and loopback/LAN bind (`PB2_DATA_DIR`/`PROXYBOT_DATA_DIR`, `PB2_PROXY_PORT`,
  `PB2_TRANSPARENT_PORT`, `PB2_WEB_PORT`, `PB2_CA_PORT`,
  `PB2_BIND_LOOPBACK`). Default data-dir is the engine platform path only when
  no override is given.
- **D2 lease lifecycle:** `ProfileLease::acquire` happens before Engine/Store/
  rules/CA/listeners; `Engine::open_with_profile` (with `EngineConfig::
  with_profile_lease`) opens real SQLite schema; `CaptureRuntime::start`
  (`RuntimeConfig::with_profile_lease`) binds real explicit-proxy and
  transparent listeners and CA in the leased profile. The lease/runtime/engine/
  event thread live in the bridge-owned `EngineResources` guard and are released
  only after CaptureRuntime shutdown/join, Engine shutdown/join, event thread
  join and backend worker drop. Reconnect success also hands a newly opened
  event stream to the bridge (`adopt_event_stream`: `Some` replaces/drops any
  old receiver, `None` preserves the existing receiver), so Busy→release→
  Reconnect captures auto-refresh metrics/snapshots without manual refresh.
  Busy/schema failures are typed (`profile_busy`/`profile_schema`) in UI error/
  toast/status `backend_error_kind`, never switch profiles or fall back to Mock.
- Real snapshots map `Query::Setup`, `Query::Sources`, `Query::ListDevices`,
  `Query::GatewayStatus`, paged `Query::ListRequests` and
  `Command::ClearCaptures` into metadata-only redacted `AppSnapshot`
  (`traffic`/`sources`/`devices`/`gateway`/`setup`/profile schema). No headers/
  bodies/tokens/CA keys/peer config in snapshots; arbitrary path/name strings
  redacted. Real engine `subscribe()` request/ws events forward from a bounded
  channel and coalesce into metrics + throttled snapshot refresh
  (`PB2_WORKER_EVENT_REFRESH_MS`, default 25 ms).
- Engine idle poll fallback was raised 50 ms→500 ms
  (`crates/proxybot-engine/src/api.rs`) after the real-engine idle CPU gate
  showed 20 Hz worker wakeups; engine/minimal regression suites pass.
  Desktop publishes `profile.json` discovery v2 (MIN-92) even though it exposes
  no local Web UI listener (`web: 0`, empty `ui_url`); Busy is enforced by the
  OS lease and discovery identifies the owning client/CA fingerprint.

## D3 entry gate — release performance on macOS arm64

Baseline fixed-rev release spike is retained under
`docs/status/evidence/min34/baseline-release/`; final real-engine evidence is
under `docs/status/evidence/min34/` (`perf-summary.json` authoritative; **27/27
checks PASS**, `MIN34_RELEASE_PERF_GATE_PASS`).

| Area | Budget | Release baseline spike | Final real-engine shell |
| --- | --- | --- | --- |
| Cold start `setup_ms` max/5 | ≤ 500 ms | 64 ms | 114 ms |
| Cold start `first_poll_ms` max/5 | ≤ 1000 ms | 106 ms | 193 ms |
| Idle 8 s CPU (user+sys) | reference | 0.14 s | 0.25 s |
| Idle 16 s CPU (user+sys) | ≤ 1.0 s | 0.16 s | 0.26 s |
| Idle 8→16 s marginal CPU | ≤ 0.10 s | 0.02 s | 0.01 s |
| Idle 16 s max RSS | ≤ 300 MiB | 165.2 MiB | 179.4 MiB |
| Idle 8→16 s RSS growth | ≤ 8 MiB | +64 KiB | −96 KiB |
| Idle heartbeat/events (`PB2_SPIKE_HEARTBEAT_MS=0`) | no periodic redraw | produced 0 / event 0 | heartbeat 0, produced 2, event 1 |
| Real-window input→encoded p95 (25 synthetic samples) | ≤ 16.67 ms | not instrumented | 13.23 ms p95 / 15.10 ms max |
| Scripted interaction frame CPU p95 | ≤ 16.67 ms, 0 over | 0.89 ms, 0/96 | 1.49 ms, 0/181 |
| Virtual-list scroll frame CPU p95 | ≤ 16.67 ms, 0 over | 0.68 ms, 0/96 | 1.27 ms, 0/96 |
| Mounted virtual rows (10,000 SQLite rows) | ≤ 64 | ≤33 | 33 |
| Headless light first frame | ≤ 100 ms | 36.92 ms | 47.97 ms |
| Headless light RSS | ≤ 256 MiB | 114.2 MiB | 131.6 MiB |
| Virtual-list scroll RSS | ≤ 256 MiB | 118.3 MiB | 135.3 MiB |
| Scripted interaction RSS | ≤ 256 MiB | 117.3 MiB (old script) | 137.2 MiB |
| Release binary size | ≤ 80 MiB | ~44 MiB | 54.69 MiB |

The synthetic input fallback now stamps handler dispatch time (not the script's
scheduled timestamp) so harness timer jitter is not counted; native OS input
still uses Rune `FrameEncoded::input_to_frame` when present. Input values are
synthetic scripted events, not physical human timing. Clipboard synthetic run:
draft 76→152 bytes, 13 samples p95 6.37 ms/max 6.53 ms, cleanup/lease release
verified.

## Production shell modules

The former 821-line `desktop/src/main.rs` is now a 28-line entry point over:

- `src/rune_ui.rs` — `RuneUi` adapter: Rune `App`/`AppSpec`/`Runtime`, hooks,
  headless `settle_ready` readiness, frame telemetry.
- `src/app.rs` — typed `AppState`/`AppConfig`, real `EngineBackend` production
  constructor, snapshot/operation/error-kind/toast/dialog state, status assembly.
- `src/bridge.rs` — Tokio `EngineBridge`, dedicated `pb2-engine-backend` worker,
  typed backend/event/command/error/snapshot contract, bounded coalescing queue,
  backpressure metrics, cancellation, reconnect, explicit close/join, real worker
  event stream + throttled refresh.
- `src/engine_backend.rs` — real `ProfileLease`/Engine/Store/CaptureRuntime
  backend with bridge-owned resource guard and redacted real-query mapping.
- `src/navigation.rs`, `src/theme.rs`, `src/components.rs`, `src/dialogs.rs` —
  Traffic/Devices/Gateway/Setup nav + real snapshot/sources/placeholders, tokens,
  toast stack, dangerous confirm modal, 10k virtual rows/IME/copy-paste.
- `src/diagnostics.rs`, `src/lifecycle.rs`, `src/redaction.rs` — redacted
  diagnostics/latency/status (`backend`/`backend_error_kind`), idempotent
  quit/close/force cleanup, redaction choke point.
- `src/tests.rs` — **26 tests** (5 real-engine integration tests covering temp
  profile startup/query/ClearCaptures SQLite changes/lease held+released/Busy+
  schema typed errors/reconnect event-stream adoption after Busy + listener
  cleanup/cancel+Drop/real worker event bursts/backpressure; shell/redaction/
  exit tests retained).

Rune types remain in desktop UI modules; core/engine/minimal remain Rune-free.
No D7 external control port added; MIN-92 adds Desktop discovery v2 publication
without a fake Web UI listener.

## Build, test and gates

Normal release build defaults data-dir to the engine platform profile; headless
and perf commands must inject a temporary profile and ports as gates do.

```bash
# Tests (25) + clippy + fmt
CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --manifest-path desktop/Cargo.toml
CARGO_PROFILE_DEV_DEBUG=0 cargo clippy --locked --all-targets --no-deps \
  --manifest-path desktop/Cargo.toml -- -D warnings
cargo fmt --manifest-path desktop/Cargo.toml --check

# Release build + real-engine headless gate (temp profile + 10k SQLite fixture)
cargo build --release --locked --manifest-path desktop/Cargo.toml
BIN=desktop/target/release/proxybot-desktop-spike
sh desktop/scripts/headless-gate.sh "$BIN" docs/status/evidence/min34/headless

# Release perf/cleanup budgets (temp real profiles + real listeners/engine)
python3 desktop/scripts/release-perf-gate.py "$BIN" docs/status/evidence/min34

# Pin/lock/license closure (allows only proxybot-core/engine local path deps)
python3 -I desktop/scripts/check_rune_pin.py

# Regression suites for the engine idle-poll fix
cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml
cargo test --locked --manifest-path minimal/Cargo.toml
```

Manual headless/publication commands must set a temp profile/ports, e.g.:

```bash
PB2_DATA_DIR=/tmp/proxybot-profile PB2_BIND_LOOPBACK=1 \
PB2_PROXY_PORT=18088 PB2_TRANSPARENT_PORT=18089 \
PB2_BRIDGE_REFRESH_DELAY_MS=0 PB2_SPIKE_HEARTBEAT_MS=0 \
"$BIN" --script desktop/scripts/headless-script.json \
  --snap out.png --tree out-tree.json --size 920x720 --scale 1 --at 4.0 --realtime --settle
```

Real-window runs use a temporary profile and reserved loopback ports; clipboard
script needs seeded rows for `rows-scroll` and synthetic pasteboard (not
physical Cmd+C/V or OS IME). `perf-interaction-script.json` is the deterministic
non-connection-dependent fixture for headless perf frame/RSS measurement;
`headless-script.json` is the full functional gate fixture run with wall-clock
pacing and `--settle` readiness.

## Explicitly blocked / not claimed

- **Windows x64 real-window runtime smoke: BLOCKED** (no Windows host/window or
  Windows target toolchain in this environment). MIN-47 compile-only precheck
  remains historical; no Windows runtime UI validation is claimed.
- **Physical OS IME (Pinyin/Japanese/Windows IME), physical Cmd/Ctrl+C/V/X/A,
  drag/selection, VoiceOver/accessibility, multi-monitor and real OS resize:
  BLOCKED** — no human/physical input or accessibility harness here.
- **Apple Developer ID signing/notarization/stapler/Gatekeeper acceptance and
  App Store distribution are not claimed** (the open-source community Preview
  is explicitly unsigned; D6-K optional signed dry-run remains separate).
  **`rune-a11y` full license clearance remains UNKNOWN** (community notice
  preservation includes its verified texts but is not legal clearance).
  `rune bundle`/installer flow, pinned Rune 1.99.1 toolchain, long-lived soak,
  privileged live Gateway start/stop, physical-device validation, D2 discovery
  metadata publication (no Web/CA HTTP UI listener) and D7 external control
  port remain out of scope/blocked.
- Full network-isolated `git-source-gate.sh` rerun was not performed here; its
  copy logic was updated for allowed path deps and syntax checked.

## Historical D0 / MIN-43 / MIN-47 records

The original feasibility spike evidence remains under `desktop/artifacts/` and
`docs/status/evidence/min47/` (debug D0/MIN-43 measurements, MIN-47 clean git-source
build and Windows compile precheck, pin/license closure). Historical artifacts
are unchanged; the single pin manifest is `desktop/rune-pin.json`, checker
`desktop/scripts/check_rune_pin.py`, license record `desktop/licenses/` +
`desktop/THIRD_PARTY_NOTICES.md`.
