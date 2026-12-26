# Third-party components

ProxyBot's own source is MIT-licensed. The Gateway Beta does **not** bundle
sing-box or any other third-party binary.

## sing-box (not distributed)

- License: GPL-3.0
- Tested validation baseline: v1.14.4, revision
  `c005f35300ce76427dc285481ec5695f5b179cd2`, Go 1.26.10, tags include
  `with_gvisor` and `with_quic`, unmodified upstream source.
- ProxyBot does not bundle, redistribute or modify sing-box; the operator must
  install it separately and is responsible for its GPL compliance.
- Runtime checks the binary path and runs `sing-box check`; exact version/
  revision/build tags are documented, not enforced by runtime code.
- If ProxyBot later bundles, modifies or commercially distributes sing-box,
  follow `docs/legal/sing-box.md` and ADR-0014 before release; qualified legal
  review is required.

## Other dependencies

Rust crates are pinned in `minimal/Cargo.lock`. Their licenses are available from
the crates in that lockfile; no third-party native binary is included in the
release archive. Release archives include `LICENSE` and this notice; published
macOS 2.0.0 archives and the prepared 2.1.1 candidate are checksum-verified only
and unsigned/unnotarized; see `docs/legal/sing-box.md`.
