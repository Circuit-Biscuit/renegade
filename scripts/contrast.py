"""WCAG contrast of the design tokens, dark (ui/base.css) and light (ui/light.css) (D114).

python scripts/contrast.py    prints each pair's ratio; exits 1 if one is under its minimum.
"""

import re
import sys
from pathlib import Path

UI = Path(__file__).resolve().parent.parent / "ui"
SURFACES = ["bg", "surface", "raised", "hover", "selected"]
TEXT = ["text", "muted", "dim", "accent", "accent-mid", "danger"]
# (colour, on these, at least)
PAIRS = [(t, SURFACES, 4.5) for t in TEXT] + [
    ("control", ["bg", "surface", "raised"], 3.0),
    ("on-accent", ["accent", "accent-hover", "danger"], 4.5),
] + [
    # Tab group colours: marks beside text, 3:1 (D159).
    (f"group-{g}", ["bg", "surface", "raised"], 3.0)
    for g in ["red", "coral", "orange", "yellow", "green", "teal", "blue", "indigo", "purple", "pink", "grey", "light"]
]


def tokens(path):
    return dict(re.findall(r"--([a-z-]+):\s*#([0-9a-f]{6})\b", path.read_text(encoding="utf-8")))


def luminance(hex_):
    def channel(c):
        c = int(c, 16) / 255
        return c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4

    r, g, b = (channel(hex_[i : i + 2]) for i in (0, 2, 4))
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def ratio(a, b):
    la, lb = sorted((luminance(a), luminance(b)), reverse=True)
    return (la + 0.05) / (lb + 0.05)


dark = tokens(UI / "base.css")
themes = {"dark": dark, "light": {**dark, **tokens(UI / "light.css")}}
failed = False
for name, t in themes.items():
    print(f"## {name}")
    for colour, backs, least in PAIRS:
        cells = []
        for back in backs:
            r = ratio(t[colour], t[back])
            failed |= r < least
            cells.append(f"{back} {r:.1f}" + (" FAIL" if r < least else ""))
        print(f"--{colour} (#{t[colour]}, {least}:1): " + ", ".join(cells))
sys.exit(1 if failed else 0)
