# Device validation record — 2026-12-25 (MIN-9, MIN-10, MIN-11)

Adapted from `docs/status/device-validation-template.md` for the CLI platform
acceptance lanes. This record is deliberately split into what was executed on
this host and what remains blocked by missing hardware or external environments.
It does not close the Windows x64 physical-device, macOS Intel real-machine,
external clean Mac, or physical-phone acceptance gates.

## Build under test

| Field | Value |
| --- | --- |
| Products under test | Published ProxyBot CLI v2.0.0 (`minimal-v2.0.0`, tag commit `1fa466e`) and v0.1.13 (`minimal-v0.1.13`, tag commit `ea189dd`) |
| Evidence worktree baseline | Task-assigned `main@92cb462`; branch `claude/device-validation` |
| Build kind | GitHub release assets downloaded from `mbpz/proxybot` releases |
| Host | Mac mini (Mac16,10), Apple M4, 16 GB, macOS 27.3.1 (26C91), Darwin 27.3.0, arm64 |
| Tester | Claude Code (cmux Claude device-validation worktree) |
| Date | 2026-12-25 |

## Host and hardware evidence

| Capability | Observed | Availability |
| --- | --- | --- |
| macOS arm64 | `uname -m` = `arm64`; Apple M4 | Available (this host) |
| Windows x64 physical machine | No Windows host identified; Windows VM apps (Parallels/VMware/UTM/VirtualBox/CrossOver) absent; `wine` not found | **Unavailable** |
| macOS Intel physical machine | Host is arm64; no Intel hardware. Rosetta `oahd` is present and `arch -x86_64 /usr/bin/true` exits 0, but Rosetta is explicitly **not** counted as Intel real-machine acceptance | **Unavailable** |
| Independent test phone | `adb devices` lists no devices; USB inventory shows no phone; `devicectl` is unavailable | **Unavailable** |
| Network | Direct `curl` to `release-assets.githubusercontent.com` failed; DNS answered `127.0.0.1`/`::1` (and `raw.githubusercontent.com` answered `0.0.0.0`/`::`). Existing OS proxy at `127.0.0.1:7897` (`scutil --proxy`, not modified) was reachable; GitHub downloads succeeded through it | Proxy-assisted only |
| System state after tests | No ProxyBot LaunchDaemon; no `/tmp/proxybot-gateway`; real user data directory absent; `ProxyBot Local CA` query in login/system keychains returned no entries (rc=0); test listeners stopped | Untouched |

No system proxy, `pf`/forwarding, LaunchDaemon, firewall, keychain trust, or
persistent CA was created or modified during this validation.

## Published asset verification (artifact evidence, not device acceptance)

All downloaded assets matched their published `.sha256` asset and the GitHub API
`digest` field. Downloaded `install.sh` / `uninstall.sh` matched the tagged source;
the 0.1.13 assets matched the existing 0.1.13 release record as well.

| Release | Asset | Size (bytes) | SHA-256 |
| --- | --- | ---: | --- |
| 2.0.0 | `proxybot-min-aarch64-apple-darwin.tar.gz` | 4,358,361 | `30983729f7f59809c297a3aba0d88e3e361e073cdee4b99b623bdc67a461b0f6` |
| 2.0.0 | `proxybot-min-x86_64-apple-darwin.tar.gz` | 4,745,447 | `ce915f9d95aaacc1795b07844aad48bea83cb4522e1349cfb5d14d2ed084d18e` |
| 2.0.0 | `proxybot-min-x86_64-pc-windows-msvc.zip` | 4,209,031 | `5639ec43be02dee0d20b153f55fbbe9722bf0d1899efad21014834ea6c0a1bea` |
| 2.0.0 | `install.sh` | 4,444 | `703f9505950b255f1e5b8eeab1cd18ad1b3d7fc28f380a1e6cc806f016627dc3` |
| 2.0.0 | `uninstall.sh` | 658 | `08d55626d98b89e0adf8de66eb257f6a763fa543fc4b04adb375d3549c281ecd` |
| 0.1.13 | `proxybot-min-aarch64-apple-darwin.tar.gz` | 3,506,006 | `a2ff8a23e04c59be5312d5c6e9dd4a88e11c7356cb8ae4dfced19ab2d6a00355` |
| 0.1.13 | `install.sh` | 4,520 | `3875171b6f209c0b2c4ec75786830d6b57291d90893d5fb4d683844102ba2fc6` |

Manifest/architecture inspection:

- `proxybot` in the 2.0.0 arm64 and 0.1.13 arm64 archives: Mach-O 64-bit arm64.
- `proxybot` in the 2.0.0 x64 archive: Mach-O 64-bit x86_64.
- `proxybot.exe` in the 2.0.0 Windows ZIP: PE32+ console x86-64.
- macOS archives contain `proxybot`, `LICENSE`, `THIRD_PARTY.md`, `uninstall.sh`;
  Windows ZIP contains `proxybot.exe`, `LICENSE`, `THIRD_PARTY.md` (no uninstall
  script; Windows has no self-uninstall/self-update implementation).
- No archive contains `sing-box`.

## MIN-9 — Windows x64 physical-device acceptance

**Verdict: BLOCKED — not accepted.** No Windows x64 physical machine and no
independent test phone/network are available on this host. Hosted CI and artifact
checks below are supporting evidence only.

| Required check | Result | Evidence / blocker |
| --- | --- | --- |
| Windows x64 physical hardware available | BLOCKED | Host is macOS arm64; no Windows VM apps; `wine` not found. VM/Wine/CI not used as substitutes. |
| Published ZIP checksum, manifest, PE architecture | PASS (artifact only) | SHA-256 matches `.sha256` and GitHub digest; ZIP contains `proxybot.exe` (PE32+ x86-64), `LICENSE`, `THIRD_PARTY.md`; no sing-box. |
| Hosted CI/release jobs | PASS (CI evidence only) | CI run `41450530110` (head `1fa466e`) success for macOS tests and Windows tests/package/UI/CA/HTTP smoke; release run `41451429010` success for all build/publish jobs. Hosted CI is not device acceptance. |
| Extract ZIP, verify with `Get-FileHash`, start `proxybot.exe` on physical Windows | BLOCKED | Requires physical Windows x64 PC; not run. |
| Windows Firewall / private-network prompt | BLOCKED | Requires physical Windows PC and another LAN device to trigger the prompt; not run. |
| Independent phone reaches Windows proxy and CA page over LAN | BLOCKED | Requires Windows x64 PC + independent test phone on the same isolated LAN; no phone attached. |
| CA download/trust and HTTPS capture on physical phone | BLOCKED | Requires physical Windows PC, independent test phone, authorized test Wi-Fi/LAN, and ability to change phone proxy and install/trust the CA. Not run. |
| Uninstall/manual cleanup and data retention on Windows | BLOCKED | Windows has no self-uninstall command; requires physical PC to stop the process, remove installed/data folders, review firewall entry, and restore phone proxy/CA. Not run. |

**Minimum hardware/topology needed for MIN-9:** one physical Windows x64 PC
(Windows 10/11, not VM/Wine) with console access and ability to approve the
private-network firewall prompt; one independent physical test phone (iOS or
Android) on the same isolated authorized Wi-Fi/LAN; outbound internet from the
PC; ability to set the phone HTTP proxy to `<PC>:8088`, open
`http://<PC>:8090/`, install/trust the ProxyBot CA (iOS Certificate Trust
Settings or Android user CA), and later clean up proxy, CA, folders, and
firewall entry.

## MIN-10 — macOS Intel real-machine acceptance

**Verdict: BLOCKED — not accepted.** This host is Apple Silicon (arm64). Rosetta
and hosted CI x64 build/package results are not Intel real-machine evidence.

| Required check | Result | Evidence / blocker |
| --- | --- | --- |
| Physical Intel Mac available | BLOCKED | Host is Apple M4 arm64; no Intel Mac; Rosetta `oahd`/`arch -x86_64` present but excluded from acceptance. |
| Published x86_64 artifact checksum and architecture | PASS (artifact only) | SHA-256 matches `.sha256` and GitHub digest; extracted binary is Mach-O 64-bit x86_64; archive manifest complete; no sing-box. |
| Hosted CI x64 build/release | PASS (CI evidence only) | CI run `41450530110` and release run `41451429010` (head `1fa466e`) both success, including Build x64. Not Intel real hardware. |
| Clean install via published `install.sh` on Intel Mac, fresh data dir start | BLOCKED | Requires physical Intel Mac; not run. |
| Explicit HTTP/HTTPS proxy, CA page/trust, HTTPS interception on Intel | BLOCKED | Requires physical Intel Mac plus authorized client/device and trust setup; not run. |
| Stop/uninstall/data retention on Intel | BLOCKED | Requires physical Intel Mac; not run. |
| 0.1.13 → 2.0.0 upgrade on Intel | BLOCKED | Requires physical Intel Mac with existing 0.1.13 data; not run. |

**Minimum hardware needed for MIN-10:** one physical Intel x86_64 Mac running a
supported macOS version, with an isolated user/HOME or clean machine, plus an
authorized test client/phone/network for explicit-proxy CA trust and HTTPS
checks; root only if testing Gateway/system trust paths (not required for the
explicit proxy lane).

## MIN-11 — macOS arm64 isolated clean-install and 0.1.13 → 2.0.0 upgrade validation

**Verdict: PARTIAL PASS (isolated local macOS arm64 validation only).** All
local, non-root checks executed in temporary isolated `HOME`, prefix, and
`--data-dir` directories against downloaded GitHub release assets passed. The
separate external clean Mac, real phone/remote LAN client, OS/keychain trust
installation, and root/Gateway paths were not run and remain open.

Isolation: every run used a fresh temporary directory tree, `env -i` with only
`PATH`/isolated `HOME`/`TMPDIR`, a temporary install prefix, explicit
`--data-dir`, and non-default loopback ports (`18088/18089/18090/18899` for the
clean run; `18188/18189/18190/18898` for the upgrade run). v2.0.0 used
`--lan-ip 127.0.0.1`; the HTTP upstream was a local `python3 -m http.server` on
`127.0.0.1:19080`; HTTPS upstream was `https://example.com/`. No root commands,
LaunchDaemons, `pf`, system proxy changes, or keychain trust commands were run.
The temporary directory was removed after collecting results.

### Network note (real observed errors)

Direct outbound downloads from GitHub release assets failed on this host:

```text
dscacheutil -q host -a name release-assets.githubusercontent.com
  -> 127.0.0.1 / ::1
dscacheutil -q host -a name raw.githubusercontent.com
  -> 0.0.0.0 / ::
curl --http1.1 -fsSL https://github.com/mbpz/proxybot/releases/download/minimal-v2.0.0/install.sh
  -> curl: (7) Failed to connect to release-assets.githubusercontent.com port 443 ... Could not connect to server
```

`scutil --proxy` showed an already-configured local HTTP/HTTPS proxy at
`127.0.0.1:7897`. Downloads and the installer/self-update commands were given
`http_proxy`/`https_proxy` pointing to that existing proxy for this test only;
no system network setting was changed. All downloaded bytes matched the
published checksums and GitHub asset digests listed above.

### Clean install, explicit proxy, dashboard/CA, stop/uninstall/data retention

Result: **PASS (60/60 checks)** on the published 2.0.0 arm64 assets.

- Installed with the published release `install.sh` (`PROXYBOT_VERSION=2.0.0`,
  temporary `PROXYBOT_PREFIX`, isolated `HOME`). Output: `Checksum verified.`,
  `Installed proxybot 2.0.0`; installed binary SHA-256 matched the extracted
  release archive binary `d423f7033fe888e6f1eee4392d62b72cf3f5f9735ffbde87ffb73b71225c32ea`.
- Fresh data directory start succeeded; `/api/setup` reported
  `platform=macos`, `gateway_supported=true`, the exact temporary `data_dir`,
  `lan_ip=127.0.0.1`, and the configured ports. Data directory contained
  `rules/apps.yaml`, `rules/passthrough.txt`, `ca.pem`, `ca.key` (mode 600),
  `history.sqlite`.
- Dashboard index `/` returned 200 and contained `ProxyBot`; 2.0.0 API endpoints
  `/api/requests`, `/api/rules`, `/api/devices`, `/api/tls/hosts`,
  `/api/ws/hosts`, `/api/qr.svg`, `/api/har` returned 200.
- CA page `/` returned 200 and linked the certificate; `/ca.crt` returned 200
  with `Content-Type: application/x-x509-ca-cert` and
  `attachment; filename="proxybot-ca.crt"`; downloaded bytes matched
  `<data>/ca.pem` and subject `CN=ProxyBot Local CA`; dashboard `/ca.crt`
  matched too.
- Explicit HTTP: `curl --proxy http://127.0.0.1:18088 --noproxy ''
  http://127.0.0.1:19080/hello.txt` returned 200 with the fixture body unchanged.
  Captured in history as `scheme=http`, `host=127.0.0.1`, `status=200`; request
  detail API returned the captured body; HAR export contained both captured
  entries.
- Explicit HTTPS: `curl --proxy http://127.0.0.1:18088 --noproxy ''
  --cacert <data>/ca.pem https://example.com/` returned 200. Captured in history
  as `scheme=https`, `host=example.com`, `status=200`.
- `SIGINT` stopped the process with exit code 0; ports 18088/18089/18090/18899
  were closed; `history.sqlite` remained with 2 rows and `PRAGMA
  integrity_check` = `ok`.
- Default `uninstall.sh` (published asset, `</dev/null`, isolated
  `PROXYBOT_DATA_DIR`/`HOME`) exited 0: removed `proxybot` and `share/proxybot`,
  kept user data (history rows still 2, CA/rules present), reported
  `no matching 'ProxyBot Local CA' found in the login/system keychain`, and did
  not change system-keychain query output.
- Destructive purge check on a copied retained data directory: isolated 2.0.0
  install then `uninstall.sh --purge --yes </dev/null` exited 0; binary, share,
  and temporary data directory removed; system-keychain query unchanged.

### 0.1.13 → 2.0.0 isolated upgrade

Result: **PASS (66/66 checks)** using published 0.1.13 and 2.0.0 assets.

- Installed 0.1.13 using the published 0.1.13 `install.sh`; checksum verified;
  `--version` = `proxybot 0.1.13`; installed binary SHA-256 matched the 0.1.13
  archive binary `1323c59feba69201a32f0d4b042eccfa70de72f99c24d296267a832be8dd5315`.
- Pre-populated data directory with custom `rules/apps.yaml` entries
  (`ValidationLocal` for `127.0.0.1`, `ValidationExample` for `example.com`)
  and a passthrough marker. 0.1.13 loaded both custom rules, captured one HTTP
  and one HTTPS request to `example.com` (both 200), classified both with
  `ValidationExample`/`rule`, persisted 2 history rows, and stopped cleanly on
  `SIGINT` with ports closed.
- Old-version defect observed while generating data: the first 0.1.13 attempt
  sent an HTTP request to `http://127.0.0.1:19080/hello.txt`; the 0.1.13 process
  aborted with:
  `thread 'tokio-rt-worker' panicked at src/capture.rs:291:30: authority from Host: InvalidUri(InvalidAuthority)`.
  2.0.0 handled the same kind of `127.0.0.1:19080` request successfully in the
  clean and upgrade runs (the 2.0.0 `upstream_authority` fix), so the upgrade
  data generation was rerun using `http://example.com/` and
  `https://example.com/` for 0.1.13.
- Upgraded in place with the 0.1.13 binary's `update --version 2.0.0` against
  published GitHub assets: output `checksum verified` and
  `updated: proxybot 2.0.0`; exit 0; upgraded binary SHA-256 matched the 2.0.0
  archive binary `d423f7033fe888e6f1eee4392d62b72cf3f5f9735ffbde87ffb73b71225c32ea`;
  `share/proxybot/{LICENSE,THIRD_PARTY.md,uninstall.sh}` matched 2.0.0 copies.
- Data untouched by upgrade: `ca.pem`, `ca.key`, `rules/apps.yaml`, and
  `rules/passthrough.txt` hashes unchanged; CA fingerprint unchanged; key mode
  still 600; CA page served the same CA.
- 2.0.0 started on the migrated data directory: setup metadata correct; custom
  rules loaded; both pre-upgrade history rows readable including detail/body and
  preserved classification; new local HTTP request (`127.0.0.1:19080/hello2.txt`)
  and HTTPS request (`example.com`) succeeded and were captured; history grew
  from 2 to 4 rows; new requests were classified by the preserved custom rules;
  `PRAGMA integrity_check` = `ok`; dashboard and CA page returned 200; `SIGINT`
  exit 0 and ports closed.
- Default `uninstall.sh` removed binary/share, kept migrated data with 4 history
  rows, reported no matching keychain CA, and left system-keychain query output
  unchanged.

### MIN-11 not covered / skipped

- Separate external clean Mac, different OS/user/network, or fresh macOS
  install — not available; results are from this arm64 host with isolated
  temporary HOME/prefix/data.
- Real phone or remote LAN client reaching the Mac LAN IP, CA install/trust on
  iOS/Android, Certificate Trust Settings, browser/Safari/WeChat interaction,
  QR scanning, and interactive dashboard use — not run (tests used loopback curl
  and the JSON/HTTP endpoints).
- Trusted CA import/removal in login/System keychain, System keychain sudo
  prompt, `pf`/IP forwarding/TUN, Gateway Beta, sing-box, LaunchDaemons, and
  passive sniffing — skipped (no root, no system trust changes).
- macOS Intel real-machine and Windows x64 physical-device runs — blocked as
  above; local arm64 results are not substitutes.
- Not tested: `proxybot update` with `latest` alias (pinned `--version 2.0.0`
  was used), 2.0.0 → 2.0.0 update, interactive TTY uninstall prompts (stdin was
  `/dev/null`), and self-signed local HTTPS upstream (HTTPS upstream was
  `example.com`).

## Commands and observed results (representative)

```text
uname -m; sw_vers
  arm64; macOS 27.3.1 (26C91), Darwin 27.3.0
system_profiler SPHardwareDataType
  Mac mini, Mac16,10, Apple M4, 16 GB
adb devices
  List of devices attached   (empty)
which wine; ls /Applications | grep -iE 'parallels|vmware|utm|virtualbox|windows|crossover'
  wine not found; no VM apps found
arch -x86_64 /usr/bin/true; pgrep -fl oahd
  exit 0; /usr/libexec/rosetta/oahd present (not used as Intel acceptance)
gh run view 41450530110 --repo mbpz/proxybot --json conclusion,headSha,jobs
  success; headSha=1fa466e...; macOS + Windows jobs success
gh run view 41451429010 --repo mbpz/proxybot --json conclusion,headSha,jobs
  success; headSha=1fa466e...; Validate, Build arm64/x64/Windows, Publish success
shasum -a 256 <downloaded assets>  vs  <asset>.sha256 and GitHub digest
  all matched (table above)
file proxybot / proxybot.exe
  Mach-O 64-bit executable arm64; Mach-O 64-bit executable x86_64;
  PE32+ executable (console) x86-64, for MS Windows
```

Clean run (published 2.0.0, isolated temp HOME/prefix/data, loopback ports):

```text
env -i PATH=... HOME=<tmp>/home TMPDIR=<tmp>/tmp \
  https_proxy=http://127.0.0.1:7897 HTTPS_PROXY=http://127.0.0.1:7897 \
  PROXYBOT_VERSION=2.0.0 PROXYBOT_PREFIX=<tmp>/prefix \
  sh <downloads>/install.sh
  -> Checksum verified. / Installed proxybot 2.0.0 ...
env -i PATH=... HOME=<tmp>/home <prefix>/proxybot start --no-open \
  --data-dir <tmp>/data --proxy-port 18088 --transparent-port 18089 \
  --web-port 18899 --ca-port 18090 --lan-ip 127.0.0.1
curl -fsS http://127.0.0.1:18899/api/setup
curl --proxy http://127.0.0.1:18088 --noproxy '' http://127.0.0.1:19080/hello.txt
  -> 200
curl --proxy http://127.0.0.1:18088 --noproxy '' --cacert <tmp>/data/ca.pem https://example.com/
  -> 200
SIGINT -> exit 0; lsof ports closed; sqlite rows=2; integrity_check=ok
HOME=<tmp>/home PROXYBOT_DATA_DIR=<tmp>/data <prefix>/share/proxybot/uninstall.sh
  -> kept user data; no matching 'ProxyBot Local CA' found in the login/system keychain
CLEAN TEST RESULT: PASS (PASS=60 FAIL=0)
```

Upgrade run (published 0.1.13 → 2.0.0, isolated temp HOME/prefix/data):

```text
PROXYBOT_VERSION=0.1.13 PROXYBOT_PREFIX=<tmp>/prefix sh <0.1.13 install.sh>
  -> Checksum verified. / Installed proxybot 0.1.13 ...
<prefix>/proxybot start --no-open --data-dir <tmp>/data \
  --proxy-port 18188 --transparent-port 18189 --web-port 18898 --ca-port 18190
curl --proxy http://127.0.0.1:18188 --noproxy '' http://example.com/        -> 200
curl --proxy http://127.0.0.1:18188 --noproxy '' --cacert <tmp>/data/ca.pem https://example.com/ -> 200
<prefix>/proxybot update --version 2.0.0
  -> checksum verified / updated: proxybot 2.0.0
<prefix>/proxybot start --no-open --data-dir <tmp>/data --lan-ip 127.0.0.1 \
  --proxy-port 18188 --transparent-port 18189 --web-port 18898 --ca-port 18190
curl ... http://127.0.0.1:19080/hello2.txt  -> 200; https://example.com/ -> 200
history rows: 0.1.13 = 2, 2.0.0 after new captures = 4; integrity_check=ok
UNINSTALL/UPGRADE TEST RESULT: PASS (PASS=66 FAIL=0)
```

Purge check (isolated copy of retained test data):

```text
install 2.0.0 -> 0.1.13/2.0.0 prefix copy; uninstall.sh --purge --yes </dev/null
  uninstall_rc=0 binary_removed=yes share_removed=yes data_removed=yes keychain_unchanged=yes
```

Post-run host state:

```text
security find-certificate -c "ProxyBot Local CA" -a -Z \
  /Library/Keychains/System.keychain  -> rc=0, empty
security find-certificate -c "ProxyBot Local CA" -a -Z \
  ~/Library/Keychains/login.keychain-db -> rc=0, empty
ls /Library/LaunchDaemons | grep -i proxybot -> none
[ -e /tmp/proxybot-gateway ] -> absent
[ -e "$HOME/Library/Application Support/ProxyBot" ] -> absent
```

## Verdict summary

| Lane | Verdict | Notes |
| --- | --- | --- |
| MIN-9 Windows x64 physical-device acceptance | **BLOCKED** | No physical Windows x64 PC, independent phone, or isolated test LAN available; ZIP/checksum/PE manifest and hosted CI verified only. |
| MIN-10 macOS Intel real-machine acceptance | **BLOCKED** | Host is arm64; no Intel hardware; Rosetta and hosted CI x64 results excluded from acceptance; x64 artifact verified only. |
| MIN-11 macOS arm64 isolated clean-install + 0.1.13 → 2.0.0 | **PARTIAL PASS (isolated local only)** | Published assets verified; clean install/HTTP/HTTPS/dashboard/CA/stop/uninstall/data-retention and isolated 0.1.13→2.0.0 upgrade passed (60/60 and 66/66 checks + purge). Separate external clean Mac, real phone/remote LAN, OS trust/keychain, and root/Gateway paths remain unverified. |

No release tags, GitHub releases, or pushes were created or modified. No
generated binaries, test logs, CA keys, or captured traffic are committed.
