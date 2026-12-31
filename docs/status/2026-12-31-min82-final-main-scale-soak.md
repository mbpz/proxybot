# MIN-82 / T11 — final-main scale, backpressure, and R10b soak

Date: 2026-12-31

Baseline: `main@80426e776c7446ffa24f21be6239e359fe9238e5`

Branch/worktree: `chore/min82-scale-soak` at
`.agents/worktrees/min82-scale-soak`

## Result

The final-main host evidence closes the previously unexecuted 100k SQLite
history/bounded-window benchmark and the R10b backpressure/detached-daemon
subset. Both CI-only artifacts were downloaded and hash-checked; no release
build, package, Preview, or Release was produced locally.

This does **not** close all of MIN-82. A continuous one-hour soak and a
separately bounded high-load GUI soak have not yet been executed. The
interactive `release-perf-gate.py` result reported by the supervisor for this
same final main is not repeated or replaced here.

## Inputs

| Input | CI evidence | Verified identity |
| --- | --- | --- |
| Desktop trial GUI | run `52916815283`, artifact `18310221224`, digest `sha256:135929c89b420e4dac31062e8a506283757ebe18995ab7a803a44c4c26efc365` | GUI SHA-256 `26851d788d1d01947792ed9e9eac9f1aa8b9ff060d1cd3f99010c0139d888e92`, manifest commit `80426e776c7446ffa24f21be6239e359fe9238e5` |
| Lite arm64 trial | run `52916865644`, artifact `18310516067`, digest `sha256:e4939a5cd747fdd658e8d844707af7069a9707574b0dc38740b1b9e7cbdff923` | archive SHA-256 `48c3cf1642e6c3552f4568cb8a0ac886a5c12688c68d83b73974f074670a89bd`; extracted `proxybot 2.2.0`, binary SHA-256 `179d518343c48dce2b2be111b91161f74dd5de9ec2fa2a1214c1c9966ad39986` |

The Desktop manifest is retained as
[`desktop-trial-manifest.json`](evidence/min82/2026-12-31-final-main-80426e7/desktop-trial-manifest.json).

## 100k history and continuous real proxy traffic — PASS

Command:

```sh
python3 desktop/scripts/traffic-bench.py \
  /private/tmp/proxybot-min82-80426e7-v1/desktop/proxybot-desktop-trial-macos-arm64 \
  /private/tmp/proxybot-min82-80426e7-v1/out-traffic
```

The existing benchmark was run without changing rows, limits, assertions, or
budgets.

* Headless 100,000-row history: 4.23 s wall, RSS 147,046,400 bytes, 400 loaded
  rows, 10 mounted virtual rows, 0 cache entries, 0 cache bytes, no tree
  warnings.
* Real window plus 40 continuous real proxy requests: 6.11 s wall, RSS
  210,108,416 bytes, 40 received, 37 inserted, 3 duplicates, 0 overflow, 236
  loaded rows, 0 cache entries, 0 cache bytes.
* The explicit proxy, transparent port, and `profile.lock` were released after
  the run.
* Previously accepted bounds remain 1,000 loaded rows, 64 mounted rows, 4
  cached details, 512 KiB detail cache, and 512 MiB RSS.

Machine-readable evidence:
[`traffic-bench.json`](evidence/min82/2026-12-31-final-main-80426e7/traffic-bench.json)
and
[`traffic-bench.txt`](evidence/min82/2026-12-31-final-main-80426e7/traffic-bench.txt).

## Bounded admission and slow-sink backpressure — PASS

Two focused engine tests passed without changing their limits:

* `bounded_queue_rejects_with_busy_and_records_backpressure_metrics`: a full
  configured queue rejects with typed `Busy`, records the rejection, and drains
  after release.
* `slow_handoff_sink_backpressures_wireguard_without_unbounded_queue_growth`:
  the real WireGuard runtime stops admitting payload before an unbounded
  2 MiB sink accepts it, while keeping one active flow and zero TCP drops.

## R10b CI-artifact soak — PASS

Command:

```sh
PROXYBOT_BIN=/private/tmp/proxybot-min82-80426e7-v1/minimal/extracted/proxybot \
R10B_SOAK_ROUNDS=16 \
R10B_TLS_SOAK_ROUNDS=12 \
R10B_SOAK_SLEEP_MS=60 \
R10B_SLOW_SINK_ROUNDS=3 \
cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine r10b_ \
  -- --ignored --nocapture --test-threads=1
```

The Rust test harness was a lightweight debug build; every spawned ProxyBot
process came from the hash-checked CI arm64 binary. This avoids the local
release build performed by `minimal/r10b-daemon-soak.sh`.

All four real-process tests passed in 52.01 s:

* detached-daemon key lifecycle, revoke, stop, and cleanup;
* 16 live HTTP/DNS rounds: 16 accepted, 16 HTTP captured, 16 DNS relayed, 0
  failures, 0 dropped, 0 active at final sample;
* 12 live TLS MITM rounds: 12 captured rows, 12 sessions, 12 HTTPS captures, 0
  active, 0 dropped;
* three slow-sink rounds applied backpressure at about 400,732 bytes per round
  rather than allowing an unbounded 2 MiB transfer.

Resource samples stayed inside the tests' existing assertions. In the 16-round
daemon soak the daemon moved from 5,904 KiB to 6,816 KiB RSS while file
descriptors remained 15 and threads remained 12; the proxy moved from 9,648
KiB to 10,960 KiB RSS. In the 12-round TLS soak RSS moved from 21,136 KiB to
21,312 KiB and file descriptors went from 26 to 25.

Full captured output:
[`r10b-soak.txt`](evidence/min82/2026-12-31-final-main-80426e7/r10b-soak.txt).

## Remaining before MIN-82 can be marked Done

* **Hour-level soak:** the 16/12-round run is a 52-second regression soak, not
  an hour-long endurance claim. Using the same CI-only entry point,
  `R10B_SOAK_ROUNDS=1800` should exercise the live detached daemon for roughly
  one hour. A separate TLS run around `R10B_TLS_SOAK_ROUNDS=3860` is estimated
  at roughly one hour from the measured round time and must retain its raw log
  and final resource sample.
* **High-load GUI soak:** the real-window transport run proves 40 concurrent
  requests on a 100k database; it does not establish sustained GUI behavior at
  the largest intended event rate for an hour. The existing synthetic
  coalescing test and bounded engine admission are unit evidence, not a
  substitute for a long-running GUI measurement.
* **Final review:** MIN-82 should remain In Progress until those two endurance
  runs complete or the supervisor explicitly narrows its endurance gate.
