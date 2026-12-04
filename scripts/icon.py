"""Makes Renegade's Windows icon from its mark, ui/logo.svg (D124):

  packaging/windows/renegade.ico   16, 24, 32, 48, 64, 128 and 256 px, each a PNG
  packaging/windows/renegade.res   the same icon as a compiled resource, which build.rs files
                                   hand to the linker (no rc.exe needed)

Edge (or Chrome) draws the SVG at each size itself, headless, so small sizes are drawn, not
scaled down. Needs Python 3 with Pillow. Run it again after changing logo.svg:

  python scripts/icon.py
"""

import io
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image

SIZES = [16, 24, 32, 48, 64, 128, 256]
ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "packaging" / "windows"
BROWSERS = [
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
]


def render():
    """Every size side by side on one transparent page, drawn at 1:1, cut apart."""
    browser = next((b for b in BROWSERS if Path(b).exists()), None) or shutil.which("msedge")
    if not browser:
        sys.exit("needs Edge or Chrome")
    svg = (ROOT / "ui" / "logo.svg").read_text(encoding="utf-8")
    width = sum(SIZES) + len(SIZES) * 8
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        (tmp / "logo.svg").write_text(svg, encoding="utf-8")
        imgs = "".join(
            f'<img src="logo.svg" width="{s}" height="{s}" style="margin-right:8px">'
            for s in SIZES
        )
        (tmp / "strip.html").write_text(
            "<!doctype html><body style='margin:0;background:transparent;"
            f"display:flex;align-items:flex-start'>{imgs}</body>",
            encoding="utf-8",
        )
        shot = tmp / "strip.png"
        subprocess.run(
            [browser, "--headless", "--disable-gpu", "--hide-scrollbars",
             "--force-device-scale-factor=1", "--default-background-color=00000000",
             f"--user-data-dir={tmp / 'profile'}", f"--window-size={width},400",
             f"--screenshot={shot}", (tmp / "strip.html").as_uri()],
            check=True, capture_output=True, timeout=60,
        )
        strip = Image.open(shot).convert("RGBA")
    x, frames = 0, []
    for s in SIZES:
        frames.append(strip.crop((x, 0, x + s, s)))
        x += s + 8
    return frames


def png(img):
    buf = io.BytesIO()
    img.save(buf, "PNG", optimize=True)
    return buf.getvalue()


def ico(pngs):
    """An .ico whose images are PNGs (Windows Vista and later read them at every size)."""
    head = struct.pack("<HHH", 0, 1, len(pngs))
    offset = 6 + 16 * len(pngs)
    entries, data = b"", b""
    for s, p in zip(SIZES, pngs):
        entries += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(p), offset + len(data))
        data += p
    return head + entries + data


def res(pngs):
    """A .res file: one RT_ICON per image (ids 1 to n) and the RT_GROUP_ICON 1 naming them."""

    def entry(kind, name, flags, body):
        header = struct.pack("<IIHHHHIHHII", len(body), 32, 0xFFFF, kind, 0xFFFF, name,
                             0, flags, 0x0409, 0, 0)
        return header + body + b"\0" * (-len(body) % 4)

    out = entry(0, 0, 0, b"")  # the empty entry every .res starts with
    group = struct.pack("<HHH", 0, 1, len(pngs))
    for i, (s, p) in enumerate(zip(SIZES, pngs), 1):
        out += entry(3, i, 0x1010, p)
        group += struct.pack("<BBBBHHIH", s % 256, s % 256, 0, 0, 1, 32, len(p), i)
    return out + entry(14, 1, 0x1030, group)


def main():
    pngs = [png(f) for f in render()]
    (OUT / "renegade.ico").write_bytes(ico(pngs))
    (OUT / "renegade.res").write_bytes(res(pngs))
    print(f"wrote {OUT / 'renegade.ico'} and renegade.res: {SIZES}")


if __name__ == "__main__":
    main()
