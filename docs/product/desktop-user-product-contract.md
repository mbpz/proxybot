# ProxyBot Desktop 用户产品契约（MIN-94 / 产品化-01）

状态：**生效（FROZEN for MIN-95 / MIN-98 / MIN-99 / MIN-100）**
日期：2027-01-01
范围：Rune Desktop（`desktop/`）。本契约冻结面向普通用户的主流程、信息架构、统一状态机与文案映射，后续实现与测试必须以本文件的可引用标识（`goal.*` / `mode.*` / `state.*` / `copy.*` / `term.*`）为准。

> 原则：主界面只回答用户的问题（我在做什么 / 现在是什么状态 / 下一步做什么）；所有工程诊断仍然真实可查，但只能通过详情或“高级诊断”按需进入。任何成功状态必须来自真实后端结果；无法确认时显示“需要检查/未知”，不允许乐观成功或伪造通过。

## 0. 当前实现盘点（2027-01-01，main @ 390787b）

| 位置 | 现状 | 与本契约的差距 |
| --- | --- | --- |
| `desktop/src/navigation.rs` | 主导航 `Traffic / Devices / Gateway / Setup` 四项，文案含“流量记录与实时捕获”“网关状态与兼容性检查”“代理设置、公开 CA 与诊断信息” | 按引擎模块组织；无首页/规则；诊断混在 Setup |
| `desktop/src/components.rs` | 侧栏显示 `nav-traffic / nav-devices / nav-gateway / nav-setup`；顶部常驻“bridge/connection/operation”摘要与刷新/取消/断开/重连工具栏；Setup 页混排代理、CA、peers、doctor、清空数据 | 工程状态占据主路径；缺少统一主操作；诊断未下沉 |
| `desktop/src/app.rs` | `initial_route` 默认 `Traffic`；`navigate_to`、`load_d5_for_route` 按旧路由加载 | 无“开始/停止/恢复”统一主操作；无产品状态机 |
| `desktop/src/guide.rs` | 使用指南把 HTTP/网关/WireGuard 写成长说明，明确要求“用户自行安装 GPL-3.0 sing-box”“需要 macOS root/TUN/pf”“设置 PROXYBOT_LAN_IP”“打开 Setup/Traffic/Gateway 页面” | 与“安装即用、普通用户不装外部程序”直接冲突，需由 MIN-96/97/98 替换 |
| `desktop/src/d5_models.rs` | Devices/Gateway/Setup 模型；`DeviceEvidence` 暴露 confirmed/inferred/unknown；Gateway 页展示 doctor、flow counters、peers、rotate/revoke | 术语与操作面向开发者；普通用户无需理解 peer/key/lease |
| `desktop/src/engine_backend.rs` | `PROXYBOT_SINGBOX_PROGRAM` / `PROXYBOT_SINGBOX_BIN` 注入外部 sing-box；wireguard 走 host sidecar | MIN-96 必须改为内置资源解析与校验 |
| `desktop/scripts/*`、`.github/workflows/desktop-preview-release.yml`、`.github/scripts/desktop_release_package.py` | 预览包已内置 `minimal` CLI sidecar；sing-box / WireGuard 运行时仍依赖外部安装 | MIN-96 需要把三类运行组件与许可证材料纳入同一下载产物 |

## 1. 三条用户旅程（可从开始逐步绘制）

### 1.1 旅程 A：调试网页/App 请求（HTTP 代理，默认首选）

1. 安装 → 首次打开 → 首页显示“开始调试”，没有任何必须先理解的后端选项。
2. 选择目标：“调试网页/App 请求”；产品自动选择 HTTP 代理（显式代理）。
3. 四步向导（`wizard.http.*`）：
   - 步骤 1 准备并安装证书/配置：应用内显示 CA 安装状态与二维码；未安装时显示“还没有安装证书”与安装按钮，不显示成功。
   - 步骤 2 设置设备代理：显示真实绑定的 `LAN IP:端口`（不读取环境变量覆盖作为普通路径），提供复制；给出系统/手机设置路径。
   - 步骤 3 测试连接并确认捕获到预期流量：应用发起真实测试请求并查询捕获记录；未观察到预期请求时显示“没有看到流量”及下一步（检查代理是否生效、CA 是否信任、是否 HTTPS）。
   - 步骤 4 停止并恢复设备与主机：一键停止；显式列出需要恢复的设备侧设置（关闭 HTTP 代理、移除用户 CA，MIUI 旧代理缓存需重启）。
4. 使用中：首页状态“已连接”，设备数、最近捕获时间、测试结果真实展示；网络活动页可筛选。
5. 停止/退出：主操作“停止并恢复”；退出后不遗留监听器或代理设置。

### 1.2 旅程 B：接入不读取代理的 App/整台设备（局域网透明网关）

1. 首页选择目标：“接入不读取代理的 App/整台设备”；产品选择局域网透明网关。
2. 若主机需要授权：状态变为“需要授权”，主操作“授权后台服务”，只出现系统授权提示（不出现终端、sudo、LaunchDaemon、pf 文案）。
3. 四步向导（`wizard.gateway.*`）：
   - 步骤 1 准备：应用确认内置网关运行时已就绪（安装包自带并校验）；显示 CA 安装（如启用 HTTPS 解密）。
   - 步骤 2 设置设备网关：显示真实 Mac LAN IP 与需手动填写的手机静态 IP/网关/DNS；强调设备无需 root/ADB，不改路由器。
   - 步骤 3 测试：真实发起并捕获测试请求；明确说明仅解密信任用户 CA 的 HTTPS，证书固定应用会失败；UDP/QUIC/DNS 能力按实际捕获策略提示。
   - 步骤 4 停止并恢复：一键停止；提示将设备 Wi‑Fi 改回 DHCP/自动、关闭代理/VPN并确认联网恢复。
4. 使用中：首页显示“部分可用/异常”或“已连接”（依据后端 health），任何租约/守护进程/权限修复自动处理，用户只看到结果。
5. 退出、睡眠唤醒、Wi‑Fi/有线切换、LAN IP 变化：产品尝试自动收敛；失败时显示“正在恢复”或“需要检查”及一个可执行修复动作，不显示成功。

### 1.3 旅程 C：跨网络接入设备代理（WireGuard）

1. 首页选择目标：“跨网络接入设备代理”；产品选择 WireGuard，并明确标注设备端要求：“手机需安装 WireGuard 客户端并导入配置”。
2. 四步向导（`wizard.wireguard.*`）：
   - 步骤 1 准备连接配置：应用自动生成/轮换 peer 密钥与配置二维码；一次性私钥只显示一次，不写入日志、诊断、快照或长期 UI 状态。
   - 步骤 2 在设备启用 VPN：显示客户端导入步骤；状态等待设备上线（“等待设备”）。
   - 步骤 3 测试连接：设备上线后真实测试请求是否进入捕获；离线/握手未知时显示“等待设备”而非成功。
   - 步骤 4 停止并恢复：一键停止并撤销本次会话 peer；提示设备关闭 VPN。
3. 使用中：显示设备在线数、最近成功捕获；peer 轮换/撤销由产品自动完成。
4. 停止/退出：不遗留服务端监听或系统 VPN 配置；配置二维码/私钥按清理规则移除。

### 1.4 非普通路径（仅高级设置显式覆盖）

- 高级设置允许选择后端（HTTP 代理 / 透明网关 / WireGuard），但只在用户明确打开“高级设置”后出现；默认选择必须来自 1.x 的自动规则。普通流程不出现 SingBox/WireGuard/TUN/pf 选项。

## 2. 主信息架构（IA）

主导航五项（`NavRoute` 目标值，`id` 为 headless 可观察 key）：

| 顺序 | 路由 | 中文名 | 回答的用户问题 | headless key | 包含内容 |
| --- | --- | --- | --- | --- | --- |
| 1 | `Home` | 首页 | 现在是什么状态？下一步做什么？ | `nav-home` / `page-home` | 当前状态、一个主操作（+至多一个次操作）、当前模式、已连接设备、连接测试入口、向导入口 |
| 2 | `Devices` | 设备 | 哪些设备接入了？如何添加/移除？ | `nav-devices` / `page-devices` | 添加设备、扫码/配置二维码、在线状态（仅后端可证明）、移除、重命名；peer/key 生命周期自动处理 |
| 3 | `Activity` | 网络活动 | 我的设备/应用访问了什么？结果如何？ | `nav-activity` / `page-activity` | 设备、应用、域名、结果、时间；筛选与汇总；详情/技术信息展开请求头、响应体、WebSocket、TLS/SNI、计数器 |
| 4 | `Rules` | 规则 | 哪些流量会被处理、哪些直通？ | `nav-rules` / `page-rules` | 有限且真实生效的预设：整台设备/指定设备、域名或应用直通、阻断 QUIC 尝试 HTTPS TCP 回退、是否保存内容/仅元数据；每项说明范围与限制 |
| 5 | `Settings` | 设置 | 我能决定哪些事？ | `nav-settings` / `page-settings` | 端口、证书（查看/重新安装/移除）、后台运行、启动行为、更新、恢复、卸载与数据保留；不出现外部程序路径/环境变量/内部模块列表 |

二级入口：
- **高级诊断**（`Advanced`，`nav-advanced` / `page-advanced`）：从设置页内“高级诊断”或首页详情按需进入；保留 search、复制脱敏诊断、doctor/lease/flow counters/lifecycle/recovery timeline/peer rotate/revoke/内部路径/日志级别等。旧 `setup` 页的诊断区和旧 `gateway` 页的 doctor/计数/peer 管理迁移到这里。
- 兼容旧深链：`from_id` 接受旧值并映射——`traffic → Activity`、`gateway → Rules`（仅旧路由名保留兼容，界面不出现）、`setup → Settings`；旧 headless key（`nav-traffic`/`nav-gateway`/`nav-setup`）不在新界面渲染，由测试/脚本改用新 key。

每个主导航项必须有一个且仅一个 `short_label`（中文），不再显示中英并列的引擎模块名。侧栏不再常驻 `bridge/events/dropped/coalesced/operation` 文本；这些移入高级诊断。

## 3. 自动模式选择规则（`mode.select.*`）

| 条件 | 选择 | 说明文案（`copy.mode.*`） |
| --- | --- | --- |
| 目标为调试网页/App 请求，客户端可配置 HTTP 代理 | **HTTP 代理** | “使用 HTTP 代理：在设备/应用的代理设置中填写显示的地址即可开始。” |
| 目标为整台设备且设备可设置局域网网关，主机为 macOS 且内置网关运行时可用、helper 已授权（或可授权），存在可用 LAN IP | **局域网透明网关** | “使用局域网透明网关：设备无需支持代理，只需把 Wi‑Fi 网关指向这台 Mac。” |
| 目标为跨网络接入，或设备只能运行 VPN 客户端且可用 WireGuard | **WireGuard** | “使用 WireGuard：设备需安装 WireGuard 客户端并导入配置；可在不同网络间使用。” |

兜底与降级（必须如实说明，不能“假装已就绪”）：

- 非 macOS、无可用 LAN IP、内置网关运行时缺失/损坏、helper 未授权且用户拒绝：**不选择透明网关**，回退 HTTP 代理（或 WireGuard，若目标跨网络），并显示原因与下一步。
- 设备不能配置 HTTP 代理且不能设置网关（如受管理的移动设备、非 Wi‑Fi 客户端）：回退 WireGuard，并明确“设备端需安装 WireGuard 客户端”。
- 无法判断设备能力时，默认 HTTP 代理并询问“这台设备能设置 HTTP 代理吗？”，不允许静默选择透明网关。
- 高级设置才允许覆盖后端；覆盖后首页必须显示模式与说明，且测试结果按该模式真实校验。

## 4. 统一状态机（`state.*`）

| 状态 | 中文显示 | 含义（来自真实后端） | 主操作 | 次操作（至多一个） |
| --- | --- | --- | --- | --- |
| `NotReady` | 未准备 | 尚未开始或运行组件/运行时未就绪 | 开始 | 查看原因（高级诊断） |
| `NeedsAuthorization` | 需要授权 | 需要系统授权/安装后台服务 | 授权后台服务 | 改用 HTTP 代理 |
| `WaitingForDevice` | 等待设备 | 配置已就绪，等待设备接入/上线 | 查看连接步骤 | 重新检测 |
| `Connected` | 已连接 | 后端报告监听/捕获已运行且至少一路径验证成功 | 停止并恢复 | 测试连接 |
| `Degraded` | 部分可用 | 部分路径可用或出现异常（如仅代理可用、网关部分失败） | 修复/恢复 | 查看原因 |
| `Recovering` | 正在恢复 | 网络变化、崩溃恢复、停止清理正在进行 | （禁用，显示进度） | 无 |
| `Stopped` | 已停止 | 已停止且恢复完成 | 重新开始 | 查看记录 |

规则：
- 同一时刻只突出一个主操作，次操作最多一个；按钮可用性与后端事件一致，不产生乐观成功。
- `Connected` 只能在后端明确回报运行与验证成功后出现；未知/无法确认时用 `Degraded` 或 `NotReady` 并显示“需要检查”。
- `Recovering` 期间主操作禁用；恢复失败进入 `Degraded`，错误原文仅进高级诊断。
- 关闭窗口 ≠ 停止服务：后台运行偏好在设置页显式选择（退出时继续/停止），菜单栏/托盘提供快速停止与恢复。

## 5. 内部状态/原始错误 → 用户文案 → 推荐动作 → 技术详情

| 内部错误/状态（`copy.err.*`） | 用户文案 | 主操作/下一步 | 可展开技术详情（高级诊断保留原文） |
| --- | --- | --- | --- |
| CA 未信任 | “证书还没被这台设备信任，HTTPS 暂时无法解密。” | 重新安装/信任证书 | 证书指纹、安装路径、CA 端口、健康检查结果 |
| 证书固定 | “这个 App 校验了证书，无法解密它的 HTTPS；其他流量不受影响。” | 跳过该 App/改用直通规则 | TLS 失败记录、目标域名（脱敏） |
| 无可用 LAN | “没有找到可用的局域网地址，请确认已连接 Wi‑Fi 或网线。” | 重试/改用 HTTP 代理 | 枚举到的接口、排除原因（TUN/VPN/回环） |
| 端口占用 | “端口 {port} 被占用，请在设置中换一个端口。” | 打开设置/更换端口 | 端口、占用进程信息（脱敏） |
| helper 未运行/未授权 | “后台服务未运行或未授权。” | 授权/修复后台服务 | launchd 状态、helper 版本、退出码 |
| 网络变化 | “网络发生了变化，正在恢复连接。” | （自动）重试 | 旧/新 LAN IP、切换事件时间线 |
| 恢复失败 | “自动恢复失败，部分网络设置可能还保留着。” | 再次修复/查看手动恢复步骤 | 残留的 pf/转发表/DNS/监听器检查结果 |
| 运行时缺失/损坏 | “安装不完整，需要修复安装。” | 修复安装/重新安装 | 组件名、期望/实际哈希与版本、资源路径 |
| 设备离线 | “设备当前不在线。” | 重新检测 | 最后在线时间、握手信息 |
| 没有看到流量 | “没有捕获到预期流量。” | 检查代理/VPN 是否生效 | 最近请求列表、测试请求 ID、捕获计数 |
| 仅 UDP/QUIC | “这条流量使用 UDP/QUIC，可能没有被捕获；可尝试阻断 QUIC 让应用回退 HTTPS。” | 启用 QUIC 阻断预设 | 协议、计数、SNI |
| 证书固定/未授权设备 | （同上） | 仅连接自己拥有/获授权的设备 | — |

`copy.*` 文案禁止出现：`doctor`、`lease`、`flow counters`、`lifecycle`、`peer rotate/revoke`、`sing-box` 路径、环境变量名、`LaunchDaemon`、`sudo`、`TUN/pf`、`confirmed/inferred/unknown`、内部错误码作为唯一文案。原文只能放在“技术信息”。成功/失败文案必须由真实结果驱动。

## 6. 工程术语处置表

| 现术语（出现处） | 处置 | 用户替代文案/位置 |
| --- | --- | --- |
| Traffic（导航/页面/文案/测试 key） | 重命名 | 主导航“网络活动”；页面“网络活动”；保留 `traffic` 旧 id 兼容映射 |
| Devices（导航） | 重命名文案 | “设备” |
| Gateway / 网关（导航） | 拆分 | 用户旅程模式文案“局域网透明网关”；页面不再叫“网关”，状态与计数进首页/高级诊断 |
| Setup（导航/文案） | 重命名 | “设置”；诊断区迁到“高级诊断” |
| doctor（Setup/Gateway/复制诊断） | 下沉 | 高级诊断“系统检查”；普通界面不出现 |
| lease（状态/诊断） | 下沉 | 高级诊断“选择与占用”；不出现于主界面 |
| flow counters（Gateway 页） | 下沉 | 网络活动详情/高级诊断；主界面只显示请求数与结果 |
| lifecycle / recovery timeline | 下沉 | 高级诊断“运行记录/恢复事件” |
| peer rotate/revoke、key | 收敛 | 设备页“重新连接/移除设备”；底层自动处理，仅高级诊断可见 |
| sing-box / SingBox / 外部路径 / `PROXYBOT_SINGBOX_PROGRAM` / `PROXYBOT_SINGBOX_BIN` | 删除用户可见 | 由 MIN-96 内置运行时替代；设置不出现路径/环境变量；缺失只显示“需要修复安装” |
| TUN / pf / 转发 / DNS 手动设置 | 下沉 | 普通界面“透明网关”；诊断显示底层状态与残留检查 |
| LaunchDaemon / launchd / sudo / 终端 | 下沉/删除 | “后台服务”“需要授权”；不要求用户运行终端或 sudo |
| WireGuard（高级 opt-in 文案） | 保留但去“仅开发者” | 作为普通模式之一，说明设备端客户端要求与跨网络用途 |
| confirmed / inferred / unknown、lease、snapshot | 下沉 | 设备状态“已连接/可能在线/离线/状态未知”；仅诊断显示证据级别 |
| CA key / 私钥 / 一次性 peer 配置 | 不进入长期状态 | 向导一次性展示，清理规则见 MIN-98；不进日志/诊断/快照 |
| Traffic 页内部计数、WebSocket、TLS/SNI | 详情化 | 网络活动条目“技术信息”展开；保留能力 |

## 7. 能力边界（必须向用户如实说明）

- 代理/网关不会“解密所有流量”。HTTPS 明文依赖用户已安装并信任 ProxyBot 用户 CA，且对方未启用证书固定；证书固定 App 会失败或拒绝。
- UDP/QUIC/DNS 的捕获/解密能力以实际内置运行时策略为准；默认不宣称覆盖 QUIC。提供“阻断 QUIC（尝试让 HTTPS 回退 TCP）”的有限预设，但不承诺所有应用回退。
- HTTP 代理仅对读取系统/应用代理设置的客户端生效；透明网关仅限同一局域网且主机为 macOS；WireGuard 需要设备端安装 WireGuard 客户端并启用 VPN。
- 透明网关需要网络接口/路由与权限；由 MIN-97 通过应用管理的后台服务完成，普通流程不出现 sudo/终端。
- 任何地址、二维码、在线状态、计数、成功都必须来自真实绑定和测试结果；无法确认时显示“状态未知/需要检查”。

## 8. 文件影响面与后续实现约定

- MIN-95：`desktop/src/navigation.rs`（新 `NavRoute::{Home,Devices,Activity,Rules,Settings,Advanced}` 与旧 id 映射）、`desktop/src/app.rs`（首页状态、主操作、初始路由 `Home`、加载逻辑）、`desktop/src/components.rs`（新首页/规则/高级诊断、侧栏与工具栏收敛、旧页迁移）、`desktop/src/d5_models.rs`（仅保留模型，新增用户侧规则/概览模型可放 `product.rs`）、`desktop/src/tests.rs`（headless/键盘/窄窗/快照）。
- MIN-98：`desktop/src/guide.rs` 重构为向导模型，新增 `desktop/src/wizard.rs`，测试 key `wizard-*`，不再出现外部安装/终端说明。
- MIN-99：新增 `desktop/src/rules.rs`（预设生效接口，对应引擎已有规则能力）、`desktop/src/devices.rs` 或 `d5_models.rs` 的用户侧视图；网络活动汇总模型；清理敏感字段测试。
- MIN-96：`desktop/src/engine_backend.rs` / 新 `desktop/src/bundled_runtime.rs`、`desktop/scripts/`、`.github/scripts/desktop_release_package.py`、`.github/workflows/desktop-preview-release.yml`、`desktop/THIRD_PARTY_NOTICES.md`、`desktop/licenses/`；去除 `PROXYBOT_SINGBOX_*` 用户依赖（测试可显式注入假后端）。
- MIN-97：新 `desktop/src/host_service.rs` / `lifecycle.rs` 扩展、`desktop/src/license/launchd` 相关 engine 接口、设置页后台运行/恢复/卸载、测试覆盖生命周期与幂等停止。
- MIN-100：不新增本地 release 构建；只校验 CI 工件，见 `docs/product/desktop-acceptance.md` 模板。

## 9. 测试策略（供 MIN-95/98/99/100 引用）

1. **纯模型单元测试**：`goal/mode` 选择矩阵、状态机迁移、`copy.*` 映射（每条错误文案不得含禁用词）、规则/设备模型。放在 `desktop/src/product.rs` 等 `#[cfg(test)]` 中。
2. **Headless Rune 测试**（`desktop/src/tests.rs`，`RuneUi::headless`）：初始路由为首页；点击每个新 `nav-*` key 后页面 key 正确；首页只有一个主操作且点击触发真实 bridge 命令；停止/恢复状态不被乐观置为成功；旧能力（请求详情/TLS/WebSocket/导出/诊断复制/恢复）仍可达。
3. **无障碍/文案断言**：主界面与向导的元素树不得含禁用词（`doctor/lease/flow/lifecycle/rotate/revoke/SingBox/TUN/pf/LaunchDaemon/sudo/PROXYBOT_`、`Traffic/Gateway/Setup` 作为页面名）；旧 `Traffic/Gateway/Setup` 仅允许出现在高级诊断或技术详情。
4. **窄窗/键盘**：≥ 640px 窄窗无遮挡；Tab/键盘可完成主页主操作、设备选择、向导前进/返回/重试；快捷键 1–5 对应新导航。
5. **敏感字段**：一次性私钥/二维码数据在日志、诊断、快照、长期状态中不可见（复用 `redaction.rs` 与测试）。
6. **后端真实性**：使用既有 MockEngineBackend / real-headless（临时 profile）验证 UI 与 bridge 事件一致；禁止只测 UI 文案。

## 10. 下一阶段依赖（可执行约束）

- MIN-95 可直接引用第 2/4/5/6 节和 `state.*`/`copy.*` 标识实现；不得新增引擎模块级术语。
- MIN-96 负责提供内置运行时清单接口（`RuntimeManifest`/`RuntimeComponent`：名称、版本、架构、sha256、路径、许可证），MIN-97 在该接口上做 helper/服务生命周期；MIN-95 设置页只显示结果（就绪/需要修复安装）。
- MIN-98 使用第 1 节旅程与第 5 节错误映射；模式选择必须调用 MIN-94 第 3 节规则；向导状态可暂停/恢复，退出后从未完成步骤继续。
- MIN-99 设备/规则/总览模型必须读取真实后端事实；规则预设只允许后端实际支持的项；未知/推断/离线如实展示。
- MIN-100 以本契约第 3/4/7 节为验收口径，从 CI 下载最终工件，在干净 macOS 验收；无法执行的项写 BLOCKED/UNEXECUTED，不得用 Preview 冒充正式产品。
- 版本与提交：每个子项独立聚焦提交并写回对应 Linear issue；禁止本地 release 构建/打包；禁止合并、打 tag、发布稳定版（由 Codex 复核后决定）。
