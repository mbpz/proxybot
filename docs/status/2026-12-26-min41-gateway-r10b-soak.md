# MIN-41 / GW-R10b detached WireGuard daemon lifecycle and soak report

- **Date:** 2026-12-26
- **Branch:** `dsh/gateway-r10b-soak`
- **Worktree:** `/Users/doug/ai/system/proxybot/.agents/worktrees/dsh-gateway-r10b`
- **Base:** `origin/main` `3756ca1`
- **Environment:** macOS 27.3.1 (Darwin 27.3.0) arm64, 10 CPUs, rustc 1.100.1,
  cargo 1.100.1. No root, physical WireGuard device, public network, or
  external CA was used.
- **Scope:** MIN-41 goals: real detached `gateway wireguard-daemon` process
  lifecycle, key-file permissions/cleanup, rotate/revoke/restart, resource
  soak with sampling, and reproducibility. No production code change was
  required; all changes are ignored release gates, the soak script and this
  evidence record.

## 1. Reproducible gate

Script: `minimal/r10b-daemon-soak.sh`

```sh
minimal/r10b-daemon-soak.sh

# optional larger run
R10B_SOAK_ROUNDS=32 R10B_TLS_SOAK_ROUNDS=24 R10B_SLOW_SINK_ROUNDS=3 \
  minimal/r10b-daemon-soak.sh
```

The script builds the real release `proxybot` CLI and runs all ignored
`r10b_` release gates. Tests allocate isolated temp data directories, temp
key files, ephemeral TCP/UDP ports, and their own peer state. They do not
touch the user's application data directory or any existing gateway.

Manual equivalent:

```sh
cargo build --release --locked --manifest-path minimal/Cargo.toml
PROXYBOT_BIN="$PWD/minimal/target/release/proxybot" \
R10B_SOAK_ROUNDS=16 R10B_TLS_SOAK_ROUNDS=12 \
  cargo test --release --locked --manifest-path minimal/Cargo.toml \
  r10b_ -- --ignored --nocapture
```

## 2. Real detached daemon process E2E

Test: `wireguard_runtime::tests::r10b_detached_daemon_key_lifecycle_process_e2e`
(ignored; release gate).

What actually runs:

1. The test spawns the compiled release CLI as `proxybot start --data-dir
   <temp> --proxy-port ... --transparent-port ... --web-port ... --ca-port ...
   --lan-ip 127.0.0.1 --no-open` and waits for the real web API and transparent
   adapter.
2. It creates a real `WireGuardPeerManager` state file with a unique ephemeral
   WireGuard listen port, then runs the CLI
   `proxybot gateway start --transport wireguard --wg-state <temp> ...
   --wg-bind 127.0.0.1 --wg-dns-upstream 127.0.0.1:9`.
   That uses the real `wireguard_daemon::start_detached` child-spawn path.
3. A real `boringtun::Tunn` + `smoltcp` client performs the WireGuard handshake
   and a plain HTTP request through the WireGuard tunnel; the stream goes
   WireGuard daemon → signed handoff → transparent adapter → live proxy
   `CaptureHandler` → SQLite. The assertion checks the captured row is
   `gateway` / `wireguard_peer` / `confirmed` with a `device_id`, and the
   MIN-21 registry row has the peer public key, tunnel address, and
   `confirmed` confidence.
4. During the first daemon run the test checks:
   - key file mode `0600`; its parent data dir `0700`; daemon state dir `0700`;
     `state.json` `0600`;
   - neither `state.json` nor `daemon.log` contains the HMAC key value or a
     `PBWG1` handoff token;
   - the running peer list includes the expected public key with
     `identity=transport_confirmed`.
5. It stops through `proxybot gateway stop` and checks: daemon pid is gone
   (`kill(pid,0)` not alive), key file removed, state file removed, and the
   WireGuard UDP port can be re-bound.
6. It restarts the daemon and checks: new pid and instance id, new key bytes,
   old handoff token rejected by the new key file, old secret absent from the
   new state, and a second WireGuard capture maps to the same confirmed
   `device_id` with an increased session count.
7. Live peer key rotation (`rotate_peer_key` while daemon is running): old
   peer private key handshake gets no response after the reload; the rotated
   delivery captures successfully and is a new confirmed device (public key
   changed even if tunnel IP is reused).
8. Server key rotation (`rotate_server_key` while daemon is running): daemon
   reports the pending restart error; stop/restart adopts the new server
   public key; a handshake using the old device configuration/server public
   key gets no response (new server cannot decrypt it); reissuing the peer
   makes capture work again with a confirmed device.
9. Final stop repeats pid/key/state/UDP-port cleanup checks. The cleanup guard
   also runs `gateway stop` and reaps/kills the proxy child if a test panics.

Observed: the process E2E passed in release mode; repeated isolated runs took
about `3.6 s`. It also passed earlier when R10b gates were launched as separate
concurrent test processes after assigning each process test a unique WireGuard
UDP port. The final script serializes the gates inside one test process so
resource samples do not overlap.

## 3. Soak gates and measured resource baselines

All sampling uses macOS `ps -o rss=,%cpu=` for RSS and short-window CPU,
`lsof -p <pid> -Fn` for file descriptors, and `ps -M -p <pid>` for thread
count. CPU is the OS `ps` reported process percentage (short-window), not a
normalized throughput measurement.

### 3.1 Real detached daemon process soak

Test: `r10b_detached_daemon_soak_with_resource_sampling`.

- Default 16 rounds; each round creates a **new** WireGuard client (new
  handshake/reconnect), opens TCP/80, performs one HTTP request through the
  real detached daemon/proxy/capture path with a fresh `/r10b-soak-<n>` path,
  sends one DNS UDP/53 query through the tunnel to a local UDP responder, and
  closes the TCP socket gracefully.
- After the loop it asserts all soak rows are persisted as `gateway` /
  `wireguard_peer` / `confirmed` with a `device_id`; state counters show
  `http_captured >= rounds`, `tcp_accepted >= rounds`, `dns_queries/replayed
  >= rounds`, `tcp_dropped=0`, `dns_failures=0`, and bounded `tcp_active`.
- It revokes the peer at the end, waits for reload, and confirms the old peer
  private key gets no handshake response; then it checks pid/key/state/UDP
  cleanup.
- Growth guards: daemon RSS `<32 MiB`, proxy RSS `<64 MiB`; daemon fds `+16`,
  proxy fds `+32`; daemon threads `+8`, proxy threads `+16`.

Final default script run (the four R10b gates are serialized inside the test
process so resource samples are not polluted by each other):

| Metric | Daemon baseline | Daemon final | Proxy baseline | Proxy final |
|---|---:|---:|---:|---:|
| RSS (KiB) | 8176 | 9056 | 10272 | 11936 |
| FDs | 14 | 14 | 20 | 20 |
| Threads | 12 | 12 | 11 | 11 |
| `ps` CPU % | 0.0 | 0.3 | 1.0 | 0.0 |

Counters: `http_captured=16`, `tcp_accepted=16`, `tcp_active=0`,
`tcp_dropped=0`, `dns_queries=16`, `dns_relayed=16`, `dns_failures=0`.
Wall time for this gate was `32.0 s`; the shared host was under unrelated
external CPU contention at the time, so wall time is not a throughput claim.

Extended 32-round run (same host, also under unrelated load):

- daemon RSS `8208 -> 7200 KiB` (decreased), fds `14 -> 14`, threads `12 -> 12`;
- proxy RSS `10400 -> 10208 KiB` (decreased), fds `20 -> 20`, threads `11 -> 11`;
- counters: HTTP 32, TCP accepted 32, active 0, dropped 0, DNS queries 32,
  relayed 32, failures 0; elapsed `112.7 s` under the same external load.

No monotonic RSS/fd/thread growth was observed in the 16- or 32-round runs.
The first soak harness draft dropped WireGuard client objects without sending
FIN; that left server-side test connections active (8 active, daemon fds
14 -> 22). The harness was fixed to close sockets gracefully; after the fix
`tcp_active=0` and fds stayed flat. This was a test-harness artifact, not a
production leak.

### 3.2 Real TLS MITM soak

Test: `r10b_tls_mitm_soak_with_resource_sampling`.

- Runs an in-process native WireGuard runtime with a real signed handoff into
  a real Hudsucker `CaptureHandler`, real rustls TLS MITM using a local test
  CA, and a local HTTPS upstream trusted through a test-only `hyper-rustls`
  connector. Each round creates a new WireGuard client handshake and a real
  rustls client over `smoltcp` (`GET /r10b-tls-soak-<n>`), then closes the TCP
  socket.
- Default 12 rounds. Asserts 12 captured rows, all `gateway` /
  `wireguard_peer` / `confirmed` with `device_id`, `https_captured >= 12`,
  `tcp_active=0`, `tcp_dropped=0`, `session_count >= 12`.
- Growth guards: current test process RSS `+64 MiB`, fds `+24`, threads `+16`.

Final 12-round gate run (serialized with the other R10b gates inside the test
process):

- baseline RSS `14768 KiB`, fds `26`, threads `7`;
- final RSS `14960 KiB` (`+192 KiB`), fds `25`, threads `7`;
- captured rows `12`, session count `12`, https captured `12`, active `0`,
  dropped `0`; elapsed `10.9 s` (external host contention included).

An earlier isolated 8-round run: RSS `13712 -> 14176 KiB`, fds `26 -> 25`,
threads `7 -> 7`, captured rows 8, session count 8, elapsed `0.638 s`.
This is a TLS MITM loop over loopback/local CA, not public-CA or physical
device evidence.

### 3.3 Slow-sink backpressure soak

Test: `r10b_slow_sink_rounds_soak`.

- Default 3 rounds; each round starts a fresh native WireGuard runtime with a
  handoff stream that always returns `WouldBlock` (never drains). A real
  WireGuard client pumps data for 800 ms; the test asserts per-round send is
  bounded (`<2 MiB`) then verifies active=1 and dropped=0.
- Final default 3-round run: `sent_bytes=[393216, 400732, 400732]` (about
  384-391 KiB per round, bounded), RSS `10336 -> 11168 KiB`, fds `8 -> 8`,
  threads `3 -> 3`.
- Growth guards: RSS `+64 MiB`, fds `+24`, threads `+16`.

## 4. Validation

- `cargo test --locked --manifest-path minimal/Cargo.toml`: `143 passed; 0
  failed; 6 ignored` (the 6 ignored are 2 pre-existing R10 benchmarks plus 4
  R10b gates).
- `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings`:
  passed.
- `cargo build --release --locked --manifest-path minimal/Cargo.toml`: passed.
- `minimal/r10b-daemon-soak.sh`: `4 passed; 0 failed` for the ignored release
  gates; script finished in about `51 s` wall time on the shared, loaded host
  (16-round process soak `32.0 s`, 12-round TLS soak `10.9 s`, plus lifecycle
  and slow-sink gates).

### Supervisor integration review on `main`

The branch commit `5868748` was cherry-picked onto `main` `aa140bd` as
`1f303eb`; production code remained unchanged. Review follow-up hardened the
gates and corrected this report:

- slow-sink rounds now fail if no bytes were written, so the upper-bound
  assertion cannot pass vacuously;
- the TLS soak waits up to 3 s for mapped tunnels to drain and asserts
  `tcp_active == 0`;
- daemon cleanup keeps the recorded PID until exit is confirmed, so a failed
  liveness check can retry cleanup from the drop guard;
- the final script and TLS-soak descriptions now reflect that the four R10b
  gates are serialized inside the test process.

Independent integrated verification on `main` after those changes:

- `cargo test --offline --locked --manifest-path minimal/Cargo.toml`:
  `150 passed; 0 failed; 6 ignored`.
- `cargo clippy --offline --locked --manifest-path minimal/Cargo.toml
  --all-targets -- -D warnings`: passed.
- `minimal/r10b-daemon-soak.sh`: `4 passed; 0 failed; 152 filtered out`, gate
  runtime `51.59 s` after release builds.
- Process soak: daemon RSS `5648 -> 6576 KiB`, fds `14 -> 14`, threads
  `12 -> 12`; proxy RSS `8048 -> 9888 KiB`, fds `20 -> 20`, threads
  `11 -> 11`; HTTP/TCP/DNS `16/16/16`, active `0`, dropped `0`, failures `0`.
- Slow-sink soak: `sent_bytes=[393216, 393216, 400732]`, RSS
  `7488 -> 9216 KiB`, fds `8 -> 8`, threads `4 -> 4`.
- TLS soak: RSS `13280 -> 13600 KiB`, fds `26 -> 25`, threads `8 -> 8`;
  captured rows/session/https `12/12/12`, active `0`, dropped `0`.

## 5. Limits and remaining risks

- This is a short/moderate soak (16 rounds default; 32-round extended process
  run; 12-round TLS; 3-round slow sink), not an hours-long production soak or a
  capacity benchmark. Wall times were measured while unrelated host processes
  consumed CPU and are only reported as environmental observations.
- The detached daemon process soak covers HTTP/80 capture, DNS, reconnect, peer
  rotation/revoke and lifecycle cleanup. Full TLS MITM capture and slow-sink
  backpressure are soaked in-process with the real WireGuard runtime and real
  Hudsucker/rustls components, because the production proxy currently uses
  public webpki roots for upstream TLS and has no test-only local upstream
  CA/path override. No production test hook was added for that.
- RSS thresholds are allocator/cache-tolerant smoke guards, not proof of no
  leak under all workloads. `ps` CPU is short-window OS sampling; no CPU
  profiler or heap profiler was used.
- No physical WireGuard device, independent WireGuard implementation, public
  CA, browser, IPv6, QUIC, or detach-after-crash recovery test was added.
- The process tests are macOS-only (the WireGuard runtime/daemon and Unix
  permissions are macOS-gated); no Windows/Linux claim.
