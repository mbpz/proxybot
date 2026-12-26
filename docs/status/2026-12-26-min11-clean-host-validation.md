# MIN-11 hosted clean-host and system-trust validation (2026-12-26)

## Result

The MIN-11 external clean-host/system-trust gap was exercised on a disposable
GitHub-hosted macOS ARM64 VM using the published ProxyBot **2.1.1** release
assets. The workflow completed successfully and its sanitized artifact was
downloaded and inspected.

| Field | Evidence |
| --- | --- |
| Workflow run | `51904935024` — completed / **success**, head `c40bde238bb8b16f600446a483483546f5287e11` |
| Workflow | `.github/workflows/m11-clean-host-validation.yml` — `workflow_dispatch` only, `contents: read`, no publish/tag/release permission |
| Runner | GitHub-hosted ephemeral Apple VM, macOS **26.7.3** build **25G342**, `arm64`, uid 501 `runner`; not a physical Mac |
| Artifact | `m11-clean-host-validation-51904935024-1` — downloaded and inspected locally; sanitized logs only |
| Summary | **PASS=87 FAIL=0**, `VALIDATION_RESULT: PASS`, `RESIDUAL_CHECK: PASS` |

Earlier runs are retained honestly as harness history: `51901243297` was
canceled while queued, `51901676304` exposed unbounded trust-command cleanup
and was canceled, and `51903360253` was canceled by GitHub after 15 minutes
without runner allocation. Those runs are not product failures and are not
counted as evidence. The successful run used the timeout-bounded,
stage-marked harness in `c40bde2`.

## Published release assets

The workflow downloaded the public release files and checked each against
both its `.sha256` sidecar and the GitHub Release API digest/size:

| Asset | Bytes | SHA-256 |
| --- | ---: | --- |
| `proxybot-min-aarch64-apple-darwin.tar.gz` | 4,391,008 | `f572995e89eee658b672d50313e62625b4c73bf6663d503e563992725d1e352d` |
| `install.sh` | 4,444 | `703f9505950b255f1e5b8eeab1cd18ad1b3d7fc28f380a1e6cc806f016627dc3` |
| `uninstall.sh` | 658 | `08d55626d98b89e0adf8de66eb257f6a763fa543fc4b04adb375d3549c281ecd` |

The archive manifest contained `proxybot`, `LICENSE`, `THIRD_PARTY.md`, and
`uninstall.sh`, without a bundled sing-box. Extracted binary SHA-256 was
`1485fcce18cbb547353f7942f4b7c1c42422c9e7ebc48a52d9b869d7aabda696` and
`file` reported `Mach-O 64-bit executable arm64`.

## Clean install, capture, and system trust

- The published `install.sh` installed the verified arm64 archive into a fresh
  temporary prefix/HOME/data directory; installed `--version` was
  `proxybot 2.1.1`, the installed binary matched the archive, and installed
  share files matched the published release assets.
- ProxyBot started on loopback non-default ports with `--no-open`. Dashboard,
  setup metadata, rules/devices/TLS/HAR/helpers endpoints, CA page, and
  `/ca.crt` passed. The generated `ca.key` mode was `600`; downloaded CA bytes
  matched `data/ca.pem`. The CA fingerprint was unique in this run; the
  ephemeral runner had 5 pre-existing System-keychain certificates before the
  add and 6 afterward.
- Explicit HTTP through the proxy returned the local fixture and ProxyBot
  recorded the request plus decrypted body in history.
- Before trust, macOS SecureTransport `/usr/bin/curl` failed with rc 60
  (`unable to get local issuer certificate`) and `security verify-cert`
  reported the ProxyBot-issued MITM leaf untrusted.
- `sudo security add-trusted-cert -d -r trustRoot -k
  /Library/Keychains/System.keychain <data>/ca.pem` added exactly the run CA.
  Afterward `security verify-cert` trusted the leaf, SecureTransport curl over
  the explicit proxy returned **200** with `Example Domain`, and ProxyBot
  captured/decrypted the HTTPS request (successful HTTPS history count 0 → 1).
  This proves real macOS System-keychain trust, not merely `curl --cacert`.

## Stop, uninstall retention, and product cleanup

- SIGINT stopped ProxyBot with exit 0; its test ports closed and SQLite
  `integrity_check` remained `ok` with the captured rows.
- Default non-interactive `uninstall.sh` (without `--purge`/`--yes`) removed
  the binary and share directory, retained history/rules/CA/key with unchanged
  hashes and `ca.key` mode `600`, retained the trusted System-keychain CA, and
  the leaf remained trusted.
- After reinstalling the same verified published binary, the product's own
  `uninstall.sh --purge --yes` exited 0. Its log reported removal of the CA
  from `/Library/Keychains/System.keychain` and removal of user data. The
  owned certificate fingerprint disappeared, admin trust-settings query
  succeeded with count **0**, and `security verify-cert` no longer trusted the
  captured MITM leaf. Purge also removed binary, share files, and data.
- All 5 pre-existing System-keychain certificates were still present. The
  harness EXIT cleanup and workflow cleanup-only step completed without
  deleting a CA or trust entry (`HARNESS_CLEANUP_REMOVED_CA=no`,
  `HARNESS_CLEANUP_REMOVED_TRUST=no`), confirming the product cleanup did the
  work. The temporary work root was removed and only sanitized logs were
  uploaded (no private keys, CA PEM, SQLite database, or captured traffic).

## MIN-11 acceptance mapping and boundaries

| MIN-11 acceptance item | Evidence |
| --- | --- |
| Clean user/data directory; install published GitHub assets | Hosted clean ARM64 VM run `51904935024` using published 2.1.1 assets, SHA/API digest verified, PASS |
| Upgrade 0.1.13 data to current release; retained history/rules/CA | `3945cb9`: isolated macOS 27.3.1 ARM64 0.1.13→2.1.1 upgrade **PASS=100/0**, fresh 2.1.1+purge **PASS=32/0**; superseding 2.1.1 is current published release |
| Explicit proxy HTTP/HTTPS, dashboard, CA trust, stop/uninstall/data retention | Hosted run **PASS=87/0** including real System-keychain trust and product purge cleanup; real Xiaomi Mi 10 Android 13 explicit-proxy evidence in `b482625` (Chrome + Android user CA; MIUI limitation documented) |
| Isolated Gateway stop/recovery validation, not claimed as physical hardware | Hosted ephemeral macOS 26.7.3 ARM64 VM root run `51898438567`: **PASS=54/0**; launchd/TUN/pf/forwarding, injected recovery failure→retry, crash-after-uninstall→retry, final network restored. Explicitly a VM, not a physical Mac |
| Record OS/package SHA/steps/evidence; update status/roadmap/release checklist | This document plus the upgrade, physical-phone, and Gateway evidence records; current docs synchronized |

This supports closing **MIN-11** as Done for the external clean ARM64
environment/system-trust acceptance it was created to cover. The evidence is
still bounded: hosted ephemeral VM is not a physical Mac; interactive
sleep/wake, Wi-Fi/CIDR switching, physical-Mac Gateway and real-phone Gateway
routing were not executed; Windows x64 physical (MIN-9) and macOS Intel
physical (MIN-10) were canceled for unavailable hardware and are not passed;
signing/notarization/Gatekeeper on a physical external Mac remain separate
release gates. No Gateway Beta promotion or physical-device claim is made.
