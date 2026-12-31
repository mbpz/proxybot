# MIN-77 / Xiaomi 9 Gateway PF 与 handoff 身份修复

日期：2026-12-31。范围：普通 Wi‑Fi-only sing-box Gateway 真机验收暴露的两个产品缺陷。

## 现场复现

- Xiaomi 9（`f1a524f0`）使用静态 IP `192.168.3.235/24`、Mac 网关
  `192.168.3.207`、DNS `192.168.3.1`，Wi‑Fi 代理为无。
- `proxybot gateway start --transport singbox` 返回 running，TUN、sing-box、Lite
  监听均健康；但 root 只读证据 `pfctl -s info` 为 **Status: Disabled**。
- pf 关闭时手机仍可上网，但流量由 Mac 普通转发，不进入 `utun20`；真实
  `history.sqlite` 没有新增 Gateway 请求，证明原 Running 健康判断存在假阳性。
- 在同一 root 会话手动执行 `pfctl -E` 后，无需改变手机，随即可在
  `history.sqlite` 看到从 TUN/MITM 产生的 HTTP/HTTPS 请求及完整响应。
- `--client-ip 192.168.3.235` 已把合法、签名正确的 `tun_source_ip` token
  写入 `singbox.json`，token claims/HMAC 与 root 写出的 key file 一致。
  但记录仍为 `source_type=local_proxy`、`identity_source=unknown`、
  `client_ip=127.0.0.1`。

## 根因一：PF 只加载 anchor，没有启用

`install_pf` 调用了 `pfctl -a <anchor> -f` 并设置 IPv4 forwarding，却从未
调用 `pfctl -E`；健康判断只检查 supervisor、sing-box、TUN 和网卡，于是
anchor 已加载但 PF 未评估时仍报告 Running。

修复：

1. 每次 Gateway 启动在 anchor 加载后调用 `pfctl -E`，保存它返回的独立
   reference token；状态在修改 forwarding 前持久化，可供崩溃后的 stale
   recovery 使用。
2. Stop/恢复通过 `pfctl -X <token>` 只释放本 Gateway 的引用。这样若 PF 原本
   已由其他 owner 启用，不会在 Gateway 停止时被错误关闭；原本关闭时，释放
   最后一个引用后恢复关闭。
3. supervisor 心跳同时检查 PF `Status: Enabled` 与 Gateway anchor 存在规则；
   任一缺失即进入 recovery，不再持续宣告 Running。
4. 旧 state JSON 没有 PF 证明时默认 `pf_active=false`，状态视图 fail closed
   到 Stale，不延续旧版本的假阳性。

## 根因二：Lite 的 `--data-dir` 未绑定 handoff key

Gateway root 进程按 `PROXYBOT_DATA_DIR` 将 key 写到 profile；Lite `start` 虽
以 `--data-dir` 打开了同一个 profile/store，却仍调用只读取环境变量的
`default_handoff_file_path()`。因此 Lite 的 verifier 读取默认用户目录中的
旧/不存在 key，所有有效 token 都验证失败并静默降级为 local_proxy/unknown。

修复：

- 新增 `handoff_file_path(data_dir)`，Lite 明确使用解析后的 `--data-dir` 下
  `gateway-handoff.json`；只有显式设置 `PROXYBOT_HANDOFF_KEY_FILE` 时才使用
  该覆盖路径，且 root Gateway 同样遵循覆盖。
- 这只统一文件选择，不改变 HMAC、generation、network 或过期验证；伪造与
  跨实例 token 仍拒绝。

## 验证

- `gateway::run::tests`：**37 passed**，覆盖 PF token/status fail-closed、
  recovery 释放 token 且继续清理 anchor、release 失败可报告、旧 state 默认 Stale。
- handoff 显式 data-dir 路径测试：**1 passed**。
- `cargo check --locked --manifest-path minimal/Cargo.toml`：通过。
- `cargo clippy -p proxybot-engine --lib --no-deps -- -D warnings`：通过。
- 未自行伪造 root PF 结果；真实 root start/stop 与 Xiaomi 9 来源身份需由主代理
  使用修复后 CI/debug 二进制复验。
