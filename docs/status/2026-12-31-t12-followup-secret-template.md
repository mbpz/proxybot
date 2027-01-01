# R10 / T12 — 剩余验证缺口隔离复核：HTTP/SSE secret、模板/文本注入、并发语义（2026-12-31）

结论：**A/B 已完成隔离实证，未发现产品秘密泄露或模板/文本注入执行；C 已按 MIN-83 原文与 `ca_page` 实现复核，建议将满 8 连接的 fail-fast 视为“不阻塞/有界”可接受语义（仍需监督确认；若要求满额仍必须正常 GET 200，则列为后续产品实现包而非本轮擅改）。** MIN-83 保持 **In Progress**，不宣称 Done。

范围/边界：独立 worktree `/Users/doug/ai/system/proxybot/.agents/worktrees/fix-t12-followup`（分支 `fix/t12-followup`，基于 main `acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3`），本轮**只新建本报告**；未修改产品源码、许可证策略、版本、发布工作流、PR #50/#51；未本地 release build/打包/tag/release。所有探针仅使用 `/private/tmp/proxybot-r10-t12-followup-2026-12-31` 下的隔离 profile、随机高位端口、合成 secret/文本和已发布 Lite CI sidecar（只读，SHA-256 `0de9c3fa8c1cbda97eff374f840358ef33f4ada4773fcf98d4fd545cb358f2d3`）；未读取真实 profile、手机、正式 CA 或真实流量。

## A. Lite Web/SSE WireGuard peer private key 与 handoff secret 独立哨兵注入 — PASS

### A1. 真实持久化字段与官方创建路径（只读源码 + 隔离 CLI）

- **WireGuard peer 状态**：`gateway peer add <NAME> --state <profile>/wireguard/peers.json --qr none`（官方 CLI 路径；`minimal/src/wireguard_peer.rs` + `gateway/wireguard_peer.rs`）。
  - 官方 CLI 一次性输出（stdout）含 `Device private key:` 与 device config/QR；**device private key 不持久化**（probe 验证 `device_private_key_absent_from_peers_json=true`；仅存在于内存和一次性交付）。
  - `peers.json`（0600）持久化字段：`schema_version`、`server_key_generation`、`config`、`server_private_key`、`peers[].public_key` 等；peer 记录**只存 public_key**，不存 peer private key（`PeerRecord` 源码）。
- **handoff secret**：`<profile>/gateway-handoff.json`（默认 `platform::data_dir()/gateway-handoff.json`，可用 `PROXYBOT_HANDOFF_KEY_FILE` 覆盖；由 `HandoffSigner::write_key_file` 以 0600 原子写入）。字段：`version`、`instance_id`、`generation`、`network`、`issued_at_ms`、`not_after_ms`、`key`（base64 32 字节 HMAC key）。token 格式为 `v1.<claims-b64url>.<hmac-sha256-b64url>`（`gateway/handoff.rs`）。
- **隔离构造**：probe 用合法格式合成密钥/令牌：官方 CLI 生成隔离 peer（捕获 device private key 仅在内存）；从临时 `peers.json` 读取 server private key 仅在内存；以 0600 写入合法 schema 的合成 `gateway-handoff.json`（随机 32 字节 key）；按 `handoff.rs` 字段/HMAC 规则构造 Unknown-peer handoff token。原始 secret 仅存在于内存/0600 临时 profile，探测结束后删除；证据只保留 secret ID、长度、SHA-256 与布尔结果。
- **Web API 数据流（源码）**：`minimal/src/web.rs` 共 27 条路由，**没有任何 peer/handoff 路由**（`route_handoff_or_peer_endpoints_present=[]`）。`/api/gateway/status` 读取 `wireguard-daemon/state.json`（仅 public peer 元数据）；`/api/gateway/doctor?transport=wireguard` 对 `peers.json` 仅做 `preflight_state`，响应明示 “no key material is read or displayed by the doctor”；`DeviceRecord` 只有 `public_key`，无 private key/secret 字段；handoff key 只被 `main.rs` 的 `HandoffRuntime` 在运行时加载，不进入 Web DTO。现有证据支持 **handoff key/token 在 HTTP surface 为 N/A**，不是遗漏。

### A2. 运行中真实 Lite Web API/SSE 逐端点检查

探针脚本：`/private/tmp/proxybot-r10-t12-followup-2026-12-31/probe/http_sse_template_probe.py`（运行于隔离 profile，随机端口；服务日志仅存脱敏副本）。

覆盖并实际请求的端点/路由（共 31 个 HTTP 检查 + SSE + 带 handoff header 回显检查）：

- 页面/静态/证书：`/`、`/curl.js`、`/gateway-ui.js`、`/tls-hints.js`、`/ca.crt`、CA 端口 `/` 与 `/ca.crt`；
- API：`/api/setup`、`/api/gateway/status`、`/api/gateway/doctor?transport=singbox`、`/api/gateway/doctor?transport=wireguard`、`/api/requests`、`/api/devices`、`/api/registry/devices`、`/api/registry/devices/<不存在 id>`、`/api/requests/1`、`/api/ws/hosts`、`/api/ws`、`/api/tls/hosts`、`/api/rules`、`/api/har`、`/api/har/summary`、`/api/qr.svg`；
- SSE：`/api/stream`（原始 socket 读取初始事件流）；
- 不存在的 peers/registry/detail/handoff 路由：`/api/peers`、`/api/gateway/peers`、`/api/gateway/handoff`、`/api/handoff`、`/api/registry`、`/wireguard/peers.json`、`/gateway-handoff.json` → 实际均为 **404**（记录 404，不伪造路由）；
- 带 `X-ProxyBot-Handoff: <synthetic token>` 请求 `/api/setup`，检查响应是否回显；
- 服务 stdout/stderr 日志扫描；Lite 无 toast/diagnostic API，**N/A**（doctor 响应已作为诊断表面扫描）。

结果（`evidence/http-sse-secret-probe.json`）：

- 4 类秘密哨兵（device private key、server private key、handoff key、handoff token）在全部 HTTP 响应、SSE、服务 stdout/stderr 中出现次数均为 **0**；`any_secret_leak_http_sse=false`、`any_secret_leak_all=false`；无 `PRIVATE KEY` 标记。
- `api_gateway_doctor_wireguard`：200，`doctor_says_no_key_material_read_or_displayed=true`；`api_gateway_doctor_singbox`：200。
- SSE：HTTP 200，读取 142 字节初始流，无 secret leak。
- 服务日志：895 字节，无 secret leak；日志已脱敏保留于 `evidence/lite-web-stdout-stderr.log`。
- 证据目录终扫描：`evidence_secret_scan.clean=true`（无 raw secret 落入 evidence）。
- 清理：进程退出（SIGTERM，code -15）；proxy/transparent/web/CA 四个端口全部释放；临时 profile（含 0600 peers.json/gateway-handoff.json）已删除（`profile_removed=true`）。

**A 判定：PASS（HTTP/SSE 表面未泄露 peer private key/handoff secret；handoff secret 不进入 HTTP 路由，源码数据流证明为 N/A，不是未测）。**

## B. 模板/文本注入哨兵 — PASS（CA 页插值面 N/A，有静态证据）

在同一个隔离 Lite 实例上使用合成文本 payload（`{{7*7}}`、`49`、`<script>R10_TEMPLATE_MARKER</script>`、`$(touch <sentinel>)`、反引号 `touch <sentinel>`、`line1\nline2`）。payload 仅存在于 `/private/tmp` 探针/临时 profile；探测后临时 profile 删除，evidence 只保留 payload hash 与布尔结果。

- **规则文本**：`PUT /api/rules` → **200**；`GET /api/rules` → **200**, `text/yaml; charset=utf-8`。响应保留 `{{7*7}}` 原文（未被计算为 49）、`<script>...` 与 `$(touch ...)`、反引号、换行原文；哨兵文件 **未生成**（`rules_not_executed=true`）。规则仅是 YAML 声明式文本，没有模板/命令执行引擎。
- **QR/SVG 数据边界**：`GET /api/qr.svg?data=<percent-encoded payload>` → **200**, `image/svg+xml`；输出不含 `<script`（`contains_script_tag=false`），不含原始 payload（`contains_raw_payload=false`），哨兵未生成。
- **JSON 输出边界**：通过 Lite 显式 HTTP proxy 向本机临时 HTTP server 发送合成 payload 请求（loopback only；合法百分号编码 URI + 含 payload 的 `X-R10-Payload` header），`GET /api/requests` → **200**, `application/json`，有效 JSON，1 行捕获记录；`GET /api/requests/<id>` → **200**, 有效 JSON。`{{7*7}}` 与 `R10_TEMPLATE_MARKER` 作为 JSON 字符串数据保留，哨兵未生成；未出现模板求值或脚本执行。
- **静态 HTML 插值面证据**（`evidence/source-dataflow-review.json`）：`minimal/src/web.rs` 的 `CA_PAGE_HTML`/`INDEX_HTML` 均为 `include_str!` 常量；CA 页只做 `{{PROXY}}`、`{{CA_URL}}`、`{{GATEWAY_SECTION}}`、`{{GATEWAY_CLEANUP}}` 替换，值来自启动时 `setup`（`lan_ip`/`proxy_port`/`ca_url`/`gateway_supported`），**不插值规则、设备名称、handoff/peer 数据**；因此 CA 页没有运行时用户文本插值面，结果为 **N/A（有源码静态证据）**。Desktop Rune 侧按纯文本渲染（R7 源码证据），不按 HTML 模板注入假设提出不存在的模板引擎。
- 说明：`--lan-ip` 属本地启动方 CLI 配置，不是 HTTP 运行时用户可控文本；本轮不将其作为 Web 模板注入面，也未修改产品。

**B 判定：PASS（规则/QR/JSON 保持数据边界、无模板求值/脚本执行/哨兵创建；CA 页运行时用户文本插值面 N/A）。**

## C. “8 个慢连接占满时正常 GET 被 fail-fast 丢弃”语义复核 — 建议 fail-fast 可接受，需监督裁决

### C1. MIN-83 原文

MIN-83 描述第 2 项原文：**“慢/半包连接在 5 秒超时后关闭，8 个并发上限下的慢客户端不得阻塞正常 GET，端口在关闭后立即可重绑。”**

### C2. 实现（只读源码，`crates/proxybot-engine/src/runtime/ca_page.rs`）

- `MAX_CONCURRENT_CONNECTIONS = 8`；`CONNECTION_TIMEOUT = 5s`。
- accept 循环对每个新连接 `permits.clone().try_acquire_owned()`；**满额时立即 `drop(stream); continue;`**（不排队、不等待、不阻塞 accept 循环）；取得 permit 后 `spawn` 异步任务并 `timeout(CONNECTION_TIMEOUT, handle_connection(...))`；关闭/取消时 abort 连接任务并释放监听端口。
- 即 8 是“总并发硬上限”；正常 GET 在有空闲 permit 时不受慢连接 I/O 影响；满额时新连接被快速断开。

### C3. 实测对比（复用 R7 只读证据 `ca-http-probe.json`，当前源码未变）

| 场景 | 实测结果 |
| --- | --- |
| 半包慢连接 | 5.0s 后关闭，response_bytes=0 |
| 7 慢连接 + 正常 GET `/ca.crt` | **200**，0.016s，664 B 公钥证书 |
| 8 慢连接占满 + 第 9 个正常 GET | **5ms 内快速断开/reset**，无 HTTP 响应（`closed_fast=true`, `elapsed_s=0.005`） |
| 慢连接释放后正常 GET | **200**，0.004s |
| 进程退出/端口 | 端口可重绑（`port_rebind_ok=true`），无监听残留；`tasks_stopped=true` |

### C4. 裁决建议（不在本轮改代码）

- **字面解释**：“8 个并发上限”是显式硬上限；“不得阻塞正常 GET”可理解为慢客户端不得通过半包/慢读阻塞 accept 循环或使正常请求等待。当前实现满足该非阻塞/有界语义：7+1 正常 200、满额 fail-fast、释放后恢复、5s 超时、端口释放；这与 R7 的 PASS/附注一致。**建议接受 fail-fast 为当前条款可接受语义，不需要为本条做产品改动**；将本报告作为监督裁决证据。
- **严格可用性解释（备选）**：若监督裁定“即使 8 个慢连接占满，也必须让正常 GET 返回 200”，则当前实现不满足该更严格字面要求，应列为独立产品实现包（本轮未改），可选设计为：为正常请求预留槽位（例如慢连接上限 7 + 正常保留 1）、按请求路径/连接类型分类调度，或有界队列 + 超时/淘汰策略；这些都会改变并发上限语义或需要明确资源预算，需监督决策。
- **结论**：C 为 **有界非阻塞 PASS + 未决语义附注**；不是已证秘密/模板缺陷；MIN-83 保持 In Progress 直至监督确认 C 语义或提出后续实现包。

## 证据与 MANIFEST

- 证据目录：`/private/tmp/proxybot-r10-t12-followup-2026-12-31/`
  - `evidence/http-sse-secret-probe.json`：A 结构化结果（secret 仅 ID/长度/SHA-256 与布尔/哈希；无 raw secret）。
  - `evidence/template-text-injection-probe.json`：B 结果（payload hash、布尔与哈希，无 raw payload 响应体）。
  - `evidence/concurrency-semantics-review.json`：C 源码常数、R7 实测与建议。
  - `evidence/source-dataflow-review.json`：路由、secret 持久化/数据流、静态模板证据与源码 SHA-256。
  - `evidence/lite-web-stdout-stderr.log`：脱敏服务日志（已扫描无 secret）。
  - `evidence/probe-run.stdout` / `probe-run.stderr`：探针退出摘要。
  - `probe/http_sse_template_probe.py`：/tmp 探针脚本。
  - `MANIFEST.sha256`：覆盖 evidence 文件（生成后校验）。
- 脱敏：raw secret 未进入 evidence；evidence 终扫描 clean；临时 profile 与进程已清理，端口已释放。

## 剩余状态

- A：HTTP/SSE 秘密哨兵注入已独立验证（peer private key/handoff key/token 不泄露；handoff 在 HTTP surface 的 N/A 有源码数据流证据）。
- B：规则/QR/捕获请求 JSON 文本边界已验证；CA 页运行时用户文本插值 N/A（静态源码证据）；无新增模板引擎假设。
- C：实现为 fail-fast 有界非阻塞；建议接受，若监督要求满额仍正常 GET 200 则列为后续产品实现包（不改本轮代码）。
- MIN-83 仍 **In Progress**（等待 C 语义裁决及监督收口；未标 Done）。R10 报告仅新建，未 commit/push，未触碰 PR #50/#51 或其他 worktree。
