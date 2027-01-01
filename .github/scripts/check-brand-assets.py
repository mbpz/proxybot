#!/usr/bin/env python3
"""Fail when public ProxyBot brand surfaces drift from the shared artwork."""

from __future__ import annotations

import hashlib
import struct
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
CANONICAL_SHA256 = "661bdaed6070092ea4f442a36ba02c24a5eb983c2a97eb83dc6ee8cc56c79aae"
MARK_PNG_SHA256 = "1a536bd4869f263ae55c2afd45ac213e87b359a10d3081970f8348755814ff72"
APP_ICON_SHA256 = "e6975df2a3dd8b31de7e84fcc6aee520194ce4c035a9c0a135078f81ae346dde"


def require(condition: bool, message: str) -> None:
    if not condition:
        raise SystemExit(f"BRAND CHECK FAILED: {message}")


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def contains(relative_path: str, required: tuple[str, ...]) -> None:
    path = ROOT / relative_path
    require(path.is_file(), f"missing brand surface: {relative_path}")
    text = path.read_text(encoding="utf-8")
    for needle in required:
        require(needle in text, f"{relative_path} is missing {needle!r}")


svg_paths = [
    ROOT / "brand/ProxyBot.svg",
    ROOT / "desktop/assets/ProxyBot.svg",
    ROOT / "docs/assets/brand/ProxyBot.svg",
]
for path in svg_paths:
    require(path.is_file(), f"missing shared SVG: {path.relative_to(ROOT)}")
    require(
        digest(path) == CANONICAL_SHA256,
        f"{path.relative_to(ROOT)} does not match the audited ProxyBot SVG",
    )

svg = svg_paths[0].read_text(encoding="utf-8")
for forbidden in ("<filter", "<linearGradient", "<radialGradient", "<mask", "<circle"):
    require(forbidden not in svg, f"product mark must stay flat and glyph-led; found {forbidden}")
for required in (
    'viewBox="0 0 1024 1024"',
    'rx="224"',
    'fill="#0b1324"',
    'stroke="#2de2c4"',
    'd="M300 764C216 764 174 704 174 620V394C174 278 256 218 362 218H612C742 218 824 302 824 420C824 536 742 610 612 610H480C406 610 358 566 358 494C358 422 410 378 484 378H626"',
    'stroke-width="102"',
    'stroke-linecap="round"',
):
    require(required in svg, f"product mark geometry/color drifted: missing {required}")
require(svg.count("<path") == 1, "Passage Loop must remain one continuous path")
require(svg.count('<rect width="1024" height="1024" rx="224"') == 1, "Passage Loop must keep one tile only")

png = ROOT / "brand/ProxyBot-mark.png"
require(png.is_file(), "missing Desktop header raster brand/ProxyBot-mark.png")
data = png.read_bytes()
require(data.startswith(b"\x89PNG\r\n\x1a\n"), "Desktop header mark is not a PNG")
require(len(data) >= 24 and data[12:16] == b"IHDR", "Desktop header mark has no PNG IHDR")
require(struct.unpack(">II", data[16:24]) == (256, 256), "Desktop header mark must be 256 x 256")
require(digest(png) == MARK_PNG_SHA256, "Desktop header raster differs from the reviewed derivative")

icns = ROOT / "desktop/assets/ProxyBot.icns"
require(icns.is_file(), "missing generated Desktop app icon")
require(icns.read_bytes()[:4] == b"icns", "Desktop app icon is not an ICNS container")
require(digest(icns) == APP_ICON_SHA256, "Desktop app icon differs from the reviewed shared-mark derivative")

contains(
    "mkdocs.yml",
    (
        "logo: assets/brand/ProxyBot.svg",
        "favicon: assets/brand/ProxyBot.svg",
        "- stylesheets/brand.css",
    ),
)
for page in ("minimal/web/index.html", "minimal/web/ca.html"):
    contains(
        page,
        (
            'rel="icon" type="image/svg+xml" href="/brand/ProxyBot.svg"',
            'src="/brand/ProxyBot.svg"',
        ),
    )
contains(
    "desktop/src/components.rs",
    ('include_bytes!("../../brand/ProxyBot-mark.png")', '"app-brand-logo"'),
)

readmes = {
    "README.md": "brand/ProxyBot.svg",
    "README.zh-CN.md": "brand/ProxyBot.svg",
    "minimal/README.md": "../brand/ProxyBot.svg",
    "desktop/README.md": "../brand/ProxyBot.svg",
    "crates/proxybot-core/README.md": "../../brand/ProxyBot.svg",
    "crates/proxybot-engine/README.md": "../../brand/ProxyBot.svg",
}
for path, source in readmes.items():
    contains(path, (f'src="{source}"', 'alt="ProxyBot logo"'))

for path in ("docs/index.md", "docs/roadmap.md"):
    contains(path, ('![ProxyBot logo](assets/brand/ProxyBot.svg)',))
contains("docs/zh/index.md", ('![ProxyBot logo](../assets/brand/ProxyBot.svg)',))
contains("docs/stylesheets/brand.css", ('img[alt="ProxyBot logo"]', "width: 104px", "height: 104px"))

print("BRAND CHECK: PASS (1 canonical SVG, Lite, Desktop, READMEs, MkDocs and GitHub Pages)")
