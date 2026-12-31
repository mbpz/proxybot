# MIN-82 R10b 持续握手失败 RCA（2026-12-31）

结论：原始 `R10B_SOAK_ROUNDS=1800 R10B_SOAK_SLEEP_MS=60` 暴露的是产品侧
WireGuard 握手限流窗口未复位。Worker 持有 boringtun `RateLimiter` 并把同一个实例传给
每个 peer，却从未调用 `reset_count()`；boringtun 在传入外部 limiter 时会关闭自身循环中的
复位逻辑，把复位责任交给调用方。结果第一个窗口的 10 次握手耗尽后，
计数器一直不归零，服务端永久进入 `under load`，后续握手收到 cookie reply 而不是正常
handshake response，新的 TCP 会话开始显著变慢并可能超时。

## 原始失败与证据边界

- 工件：main@80426e7 的官方 CI Lite arm64 trial binary，SHA-256
  `179d518343c48dce2b2be111b91161f74dd5de9ec2fa2a1214c1c9966ad39986`。
- 原始命令明确设置 `PROXYBOT_BIN` 到该工件：`R10B_SOAK_ROUNDS=1800`、
  `R10B_SOAK_SLEEP_MS=60`。原日志保留在
  `/private/tmp/proxybot-min82-80426e7-v1/r10b-hour-http.log`：round 1 完成，约
  130.66 秒时下一轮 TCP `Established` 等待超时。
- 原始日志只打印 round 1 与最后 round，所以失败消息本身不显示精确失败 round。
  从总耗时与下面测得的前 10 次正常、之后每轮约 2.7 秒可知，它在数十轮后失败，
  不是第二轮，也不是 120 秒静默过期；原始 sleep 只有 60 ms。

## 因果证据

1. `Worker` 创建 `Arc<RateLimiter>`，传给 `Tunn::new(..., Some(rate_limiter))`。
   boringtun 的 `Timers::new` 在传入外部 limiter 时设置 `should_reset_rr=false`；
   其正常 device loop 会显式调用 `rate_limiter.reset_count()`，而 ProxyBot Worker
   没有对应调用。
2. 用未修复 Worker 和官方 CI 工件连续观察：前 10 轮快速完成；之后同一 daemon 在约
   72 秒仅完成 23 轮，每新增一轮约 2–3 秒，daemon/proxy 仍无崩溃且 `tcp_dropped=0`。
   这与此前很快可跑 16 轮的结果不同，指向握手限流/cookie 路径。
3. 新增 `wireguard_handshake_rate_limiter_rolls_over`：窗口内前 10 次得到 handshake
   response(type 2)，第 11 次正确得到 cookie reply(type 3)；等待 1.1 秒后第 12 次
   必须重新得到 type 2。移除 `reset_count()` 时该测试实际得到 type 3 并失败；恢复
   修复后通过（1.32 秒）。

## 修复

Worker 自有运行循环每轮调用 `self.rate_limiter.reset_count()`。boringtun 的
`reset_count` 自身只在满 1 秒时清零，因此既恢复标准 WireGuard 每秒限流窗口，也不会
绕过突发限额或放宽安全边界。

同时增强 R10b 证据：启动时打印实际 `PROXYBOT_BIN` 路径与来源，失败时打印当前 round、
smoltcp TCP 状态与 daemon state，每 100 轮打印资源样本，并移除最后一轮之后没有意义的
尾部 sleep。没有改预算、增加超时或减少 rounds。

## 验证与剩余 CI 门禁

- 固定修复后的 in-process runtime 回归测试通过。
- 官方 `main@80426e7` CI 工件是修复前产物；它成功复现/定位问题，不能用于声明修复
  已进入发布二进制。按仓库政策不在本地构建 release。
- 本分支提交后必须由 CI 构建新的 Lite arm64 工件，再以新 `PROXYBOT_BIN` 运行
  `R10B_SOAK_ROUNDS=1800 R10B_SOAK_SLEEP_MS=60`，随后按真实一小时目标运行更高 rounds
  或受控负载。新的 CI 工件通过前 MIN-82 保持未完成。
