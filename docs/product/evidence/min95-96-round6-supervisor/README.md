# Final CI artifact — independent supervisor acceptance

This directory records a separate acceptance run performed after the round-six
W5 artifact checks in `../min95-96-round6/`.

- Code/artifact commit: `cdc5731dce89943da46f3f3fe2b8080b97a80a91`
- CI run: `53226852663`
- Artifact: `desktop-package-dryrun-macos-arm64`, id `18436904123`
- Packaged-app driver: 40 PASS / 0 FAIL (`round4-results.json`)
- Representative screenshots: `home-connected-920.png`, `wizard-test-passed.png`, `home-620.png`
- Real device: Xiaomi MI 9, Android 11, ADB serial `f1a524f0`
- Real-device plain HTTP proxy run: packaged app bound `192.168.3.207:61936`; the
  Android global proxy was set to that endpoint. A phone curl and a system-browser
  navigation both produced live captures. The browser request changed
  `traffic_total` from 2 to 3 and `last_event` became
  `traffic live: +1 inserted, 0 pending` (`xiaomi9-http-status.json`). The phone
  proxy was restored to `:0` and the temporary packaged process was terminated.

This closes the packaged-app UI/keyboard/narrow-window and real-phone plain HTTP
proxy acceptance for MIN-95. It does not claim HTTPS/CA trust, transparent
gateway, WireGuard, stable signing, or a clean external Mac.
