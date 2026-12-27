# ProxyBot 多代理协作复盘与完成度评比

- **快照：** 2026-12-27，`main@13a4f9c`。
- **对象：** DeepSeek Harness、cmux Claude、ChatGPT / Codex 主代理。
- **依据：** Linear Mini / proxybot 的 53 个 issues、183 条评论、监督复核与合并记录，GitHub Release 实际状态，以及 `main` 上的提交和证据。
- **性质：** 这是一份基于本项目实际协作记录的观察性复盘，不是受控 benchmark，也不是模型能力的绝对排名。评分衡量的是“在本项目中的实际作用与任务适配”，不是模型总分。

## 1. 结论摘要

Linear 当前共有 **53 个 issues**：**43 Done、8 Canceled、2 In Progress**。排除取消项后的完成率为 **43/45 = 95.6%**。按任务范围、监督复核、合并提交和实际产物交叉检查，没有发现明显错标 Done 的项目；Done 只表示其声明范围内的完成，不等于所有商业、公证或物理设备验收都已完成。

当前已有实际发布物：

- Rust CLI **`minimal-v2.2.0`** 已发布，包含 Rust 原生 WireGuard Gateway Release Candidate opt-in。
- Desktop **`desktop-v0.0.1-preview.3`** 已作为 unsigned、ad-hoc signed 的开源社区 Preview 发布。`preview.2` 发现下载后的 App bundle 完整性缺陷后已废弃，`preview.3` 修复并验证了真实 LaunchServices 启动。

三者不是同一种执行角色：

- **DeepSeek Harness：** 底层系统、可靠性、安全、发布门禁与独立红队。
- **cmux Claude：** 产品工程、跨模块集成、原生 UI、平台交付与吞吐主力。
- **ChatGPT / Codex：** 主代理与监督层，负责需求澄清、架构规划、任务拆解、派工、独立验证、整合、文档和状态治理。

## 2. Issue 完成度复核

### 2.1 总体状态

| 状态 | 数量 | 复核结论 |
| --- | ---: | --- |
| Done | 43 | 可对应到监督复核、合并提交、测试或实际发布物 |
| Canceled | 8 | 均有明确取消原因，没有把取消写成已完成 |
| In Progress | 2 | 都是发布后真实存在的待解决问题 |

### 2.2 43 个 Done

Done 覆盖了 CLI 质量修复、Gateway RC、Rust WireGuard 数据面、core/engine 抽取、Rune 原生客户端、Preview 发布与供应链/许可证证据。还需保留这些范围说明：

- `MIN-23`、`MIN-26`、`MIN-38`：按开源社区 unsigned 范围完成，不代表 Apple 公证、商业稳定版或 App Store 分发。
- `MIN-11`：完成隔离安装、升级、托管干净 VM 和真实 Android 显式代理证据，不是完整商业签收。
- `MIN-25`：完成代码、性能、安全和长稳范围；完整物理 WireGuard GA 矩阵由独立 issue 管理并最终按范围取消。
- `MIN-38`：Preview 2 暴露下载后 bundle 无法打开的真实缺陷；修复为可验证的 ad-hoc bundle 签名并发布 Preview 3，旧包明确废弃。Done 的依据是修复后的真实可用产物。

### 2.3 8 个 Canceled

| Issue | 取消原因 |
| --- | --- |
| `MIN-1` | Linear 自动欢迎示例，不是 ProxyBot 交付 |
| `MIN-9` | Windows x64 物理硬件不可用；保留资产/CI 核实证据，不冒充实机通过 |
| `MIN-10` | macOS Intel 物理硬件不可用；Rosetta/CI 不计作 Intel 实机 |
| `MIN-15` | 商业 Gateway GA 父项按开源社区范围退役 |
| `MIN-24` | 完整 iPhone/Android/desktop WireGuard 物理矩阵未执行，社区 Preview 不将其作为阻塞 |
| `MIN-27` | GA 后规则动作、重写、Mock、重放和 addon hooks 不在当前开源范围 |
| `MIN-28` | gost fallback 已被 Rust 原生 WireGuard 方案取代 |
| `MIN-35` | 本地 engine 服务是尚未承诺的 v0.2 候选 |

### 2.4 2 个 In Progress

- **`MIN-53`，DeepSeek Harness：** 打包版 Desktop 缺少内置 CLI Gateway host sidecar，导致 Gateway 按钮报 `gateway host program is not configured`。验收必须是真实 arm64 App 内的 WireGuard start/stop，不是未配置路径的 typed error。
- **`MIN-54`，cmux Claude：** App 可用但缺少普通用户可直接照做的应用内指南。验收包括 HTTP 代理/CA、WireGuard Beta opt-in、Traffic/Devices/Gateway/Setup 的解释、停止恢复与最低排障，并需要真实 arm64 截图/树证据。

## 3. 工作分配与交付结构

按明确指派和监督记录中的“主责实现方”统计；父/子 issue 分别计数，不等价于代码行数或工时。

| 类型 | DeepSeek Harness | cmux Claude | ChatGPT / Codex |
| --- | ---: | ---: | ---: |
| 主责实现 Done | 17 | 21 | 不以此口径统计 |
| 共同/交叉参与 Done | 5 | 5 | 规划、监督、复核和整合 |
| 当前 In Progress | 1（MIN-53） | 1（MIN-54） | 协调、验收与状态治理 |

DeepSeek 主责的 17 个 Done：`MIN-2/3/4/12/16/17/21/25/29/36/41/44/46/47/50/51/52`。  
cmux 主责的 21 个 Done：`MIN-5/6/7/8/11/13/14/18/19/20/22/26/34/37/39/40/42/43/45/48/49`。  
共同交付：`MIN-23/31/32/33/38`。

ChatGPT / Codex 的产出主要位于控制面和整合面：制定 ProxyBot 2.0 Roadmap 与原生客户端 Workflow、把方案拆成 milestone/issues、按 ownership 安排并行 worktree、在合并前独立复跑/复核、维护 Linear 状态和范围边界，以及更新中英文 README roadmap 与修复文档状态。它的直接 Rust/UI 实现量低于两个执行代理，不能用“主责 Done 数”直接比较。

## 4. 三方能力与表现对比

以下为 1–5 分相对评分；依据是本项目已经发生的任务，不是对同一模型做公平盲测。

| 维度 | DeepSeek Harness | cmux Claude | ChatGPT / Codex | 主要依据 |
| --- | ---: | ---: | ---: | --- |
| 底层 Rust / 网络 / 协议 | 5.0 | 4.0 | 3.5 | DS 实现原生 WireGuard 数据面、transport、daemon 和硬化；cmux 强于运行时集成；ChatGPT 本项目中主要审阅而非持续实现 |
| 大型重构与系统集成 | 4.0 | 5.0 | 4.0 | cmux 完成 engine owning slice、capture/Gateway runtime 和 Rune UI 大迁移；DS 完成 core 边界与契约差分；ChatGPT 负责拆分和合并顺序 |
| 产品、原生 UI 与 UX | 3.5 | 5.0 | 3.0 | cmux 交付 Rune D3/D4、安装/签名链；DS 也完成 D5 原生页面与桥接；ChatGPT 在本项目主要做路线图与文档 |
| 独立红队与缺陷复现 | 5.0 | 3.5 | 4.5 | DS 的 MIN-50/51 找到并发、关闭后隧道继续转发等真实缺陷；ChatGPT 多次阻断不自证的安全/发布门禁 |
| 安全、供应链与证据严谨度 | 4.5 | 4.0 | 4.5 | DS 的 provenance、tamper tests 和 fail-closed 强；cmux 完成签名、泄漏扫描和安装安全；ChatGPT 坚持证据等级与实机边界 |
| 交付速度与任务吞吐 | 3.5 | 5.0 | 3.5 | cmux 主责 Done 最多、垂直切片形成快；DS 攻坚强但 D6-I 曾因开放式取证耗时；ChatGPT 多处等待复核和 CI，人工门禁较多 |
| 文档、规划与知识沉淀 | 4.0 | 4.0 | 5.0 | ChatGPT 建立 2.0 双语文档、Roadmap、Workflow 图与统一状态；两者都交付详细状态/证据文档 |
| 边界诚实与最终可接管性 | 5.0 | 5.0 | 5.0 | 三者都能区分本地、CI、真实设备、签名与发布；ChatGPT 明确修正过时 README/Release 时态 |

### 4.1 DeepSeek Harness

**当前地位：** 底层可靠性、安全与发布门禁的专门执行者，也是独立红队。它承担了项目中技术风险最高的一批 Rust/网络/协议问题，并多次把“测试全绿”背后仍然存在的真实缺陷挖出来。

**优势证据：**

- `MIN-17/21/25/29/41` 形成原生 WireGuard、设备身份、硬化、兼容后端和 detached daemon 长稳的连续性。
- `MIN-44/46/47` 建立 core、差分验证和可重复干净构建边界。
- `MIN-50/51` 的 PoC 发现 cmux runtime 的 F1–F5、关闭后 CONNECT/WebSocket 仍转发、CA Debug 泄漏和 SNI 校验问题；`MIN-52` 再由 DS 完成修复。
- 在许可证未知项上坚持保留 `rune-a11y UNKNOWN`，用可验证来源和随包 notices 解决问题，没有伪造 SPDX 或法律结论。

**短板证据：**

- MIN-23 初版把签名 secrets 放在 job 级；MIN-38 初版发布门禁存在自证 JSON、架构校验、许可证建模和 archive 校验缺口，均被退回整改。
- D6-I 曾使用全量 O(N²) 相似度扫描，15 分钟、1632 步、约 665M tokens 仍未收敛，需要监督中止低收益分析并限定精确 hash/diff；说明需要预先给足时间盒和止损条件。
- D6-L 本地 contract 通过，但首次真实 CI 暴露离线 metadata 未 fetch 全部依赖；说明静态断言不能替代真实托管环境验证。

**最适合的任务：** 协议与并发、安全边界、失败注入、独立评审、供应链证明、发布门禁、难以复现的运行时缺陷。

### 4.2 cmux Claude

**当前地位：** 产品工程与集成主力。它把抽象架构转成 Gateway、Rust engine、Rune 原生客户端、安装与发布链，是 Done 数量和产品覆盖面的最大贡献者。

**优势证据：**

- `MIN-18/19/20/22` 连续交付 peer/QR、认证 handoff、策略/计数和 Gateway UI，形成完整产品能力。
- `MIN-39/45/48/49` 完成 profile lease、engine owning slice、capture runtime 和 Gateway runtime 等大范围重构。
- `MIN-34/37` 完成 Rune 原生壳与实时 Traffic；D6-J/K 交付无 sudo 安装、回滚、签名/公证凭据门禁和泄漏扫描。
- `MIN-23/26/15` 完成 Gateway 开源范围审计、ADR-0020 和实际 2.2.0 发布收口。

**短板证据：**

- MIN-19 的 handoff 凭证生命周期/日志、MIN-34 的首次失败后重连、MIN-39 的并行端口和取消期 lease、MIN-48/49 的 worker 阻塞/生命周期问题都曾导致返工。
- D6-K 初版未在 sign/verify 自身强制 license clearance，子工具继承过多 secrets，泄漏扫描漏 decoded P8/P12/PEM，被安全复核阻断后整改。
- 说明其在跨模块推进和产品速度很强，但异步关闭、取消、权限和敏感值生命周期的第一次实现应默认安排对抗审查。

**最适合的任务：** 跨层产品切片、Rune/Web UI、平台集成、安装发布体验、大型迁移、需要同时推进多个文件和证据的任务。

### 4.3 ChatGPT / Codex 主代理

**当前地位：** 控制面与最终责任人。它不主要与两个 worker 竞争写代码吞吐，而是决定做什么、谁来做、什么算完成、证据是否成立，以及何时合并或退回。

**优势证据：**

- 把“Rune 原生客户端”从选型收敛为 ProxyBot 2.0 Roadmap、Workflow 图、milestone 和 D0–D7 issues，并把依赖、验收和安全边界写成可执行任务。
- 坚持小范围 ownership、独立 worktree、先复核再合并；对 MIN-23/34/38/39/48/49/D6-K 等给出明确阻断和整改要求。
- 不只接受代理自报：复跑测试、核对证据 MANIFEST、比对实际 GitHub Release 和 tag，区分“构建中、已发布、实机通过、签名通过”。
- 修复中文/英文 README 的过时“即将发布”状态、新增 Roadmap，并清理 30 多个积累的 worktree/本地分支，恢复仓库可维护性。

**短板证据：**

- 直接 Rust、网络协议、UI 和打包代码产量明显少于两个执行代理；当前项目的深层实现仍高度依赖 DS 与 Claude。
- 人工监督入口多：大量串行审批、复跑和状态核对会让主代理成为吞吐瓶颈，并容易在多个并发任务切换时产生上下文压力。
- 初始任务描述有时过于开放。D6-I 的失控取证说明主代理应更早规定时间预算、命令超时、禁止的全量扫描及“无法证明就保留 UNKNOWN”的止损规则。
- 文档与环境状态曾短暂漂移：tag 已推送、发布 workflow 已变化，但 README 仍写“即将准备”；大量已合并 worktree 也需要后续专项清理。应进一步自动化状态同步与 stale worktree 回收。
- 本报告由 ChatGPT / Codex 参与撰写，因此对其评分存在天然自评偏差，不能替代用户或独立评审者判断。

**最适合的任务：** 模糊需求收敛、技术方案与里程碑、任务路由、风险分级、独立验收、冲突协调、发布门禁、文档与最终整合。

## 5. 综合判断与委派建议

没有一个代理在所有维度绝对领先：

- 论底层系统深度、独立找真 bug 和安全证据，**DeepSeek Harness 最强**。
- 论产品落地、UI/集成覆盖、交付速度和把系统做成可用产品，**cmux Claude 最强**。
- 论目标定义、任务拆解、质量门禁、跨代理协调和最终事实治理，**ChatGPT / Codex 主代理不可替代**。

当前最稳妥的分工是：

1. **DeepSeek Harness** 负责协议、并发、关闭/重连、安全边界、供应链和独立红队；任务必须带时间盒和明确止损规则。
2. **cmux Claude** 负责产品切片、UI、平台集成和大规模迁移；涉及 secrets、权限、取消与生命周期时先安排独立审查。
3. **ChatGPT / Codex** 保持主代理职责，继续负责架构与验收定义、合并门禁、实际发布核验和 Linear/文档治理；对自身输出同样使用可复现证据，而不是依赖自评。

这次协作最重要的经验是：**代理的速度必须由独立验证兜底，代理的声明必须由实际产物校验。** 现有结果不是任何单一模型独自完成，而是三种能力在明确 ownership 和严格复核下形成的组合优势。
