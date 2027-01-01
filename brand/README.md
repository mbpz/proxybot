# ProxyBot product mark

The product mark is **Passage Loop**. One continuous rounded route folds back
into a passage and turns out through its own center. The uninterrupted path is
the always-on autonomous agent loop (**Bot**); passing through the intermediary
opening and continuing outward is the proxy operation (**Proxy**).

## Design rules

- **One silhouette:** the mark is one unbroken rounded path with no arrowhead,
  letters, robot, star, nodes or added badge.
- **Flat construction:** ink `#0b1324` and signal mint `#2de2c4`; no gradients,
  shadows, glow, masks or raster texture.
- **Small-size use:** the original SVG is the source for UI marks and favicons;
  the nested passage remains one compact symbol at 16 px and 32 px.
- **Platform derivatives:** `ProxyBot-mark.png` is the 256 px raster embedded in
  the Rune Desktop header. `desktop/assets/ProxyBot.icns` is generated from the
  same SVG for the macOS application icon.

`ProxyBot.svg` is the shared source. `desktop/assets/ProxyBot.svg` and
`docs/assets/brand/ProxyBot.svg` must remain byte-identical because GitHub Pages
publishes only `docs/`. The READMEs, Lite web UI, public CA page, Desktop
header, MkDocs theme and macOS bundle all use one of these derivatives.

The earlier three-circle packet-flow graphic was retired because it read as a
network diagram, depended on glow and three colors, and lost definition at
favicon size. Historical status/evidence records that describe it remain
snapshots and are not current brand guidance.

Validate all public surfaces with:

```sh
python3 .github/scripts/check-brand-assets.py
python3 desktop/scripts/d6h-app-icon.py --check
```
