# Copyright (C) 2026 ItsAlphaNeon
# SPDX-License-Identifier: GPL-3.0-or-later
# This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

"""Generate Eros Studio's app and document icons from the official logo, assets/icon/eros-studio-logo.png.

    python tools/logo/eros_icons.py            (run from the repository root; needs Pillow)

The logo is a rounded tile on a dark square; the tile is cut out (transparent corners) and scaled. Writes:
  crates/os-app/assets/erosstudio{,-nightly}.ico   16..256 px (exe, window, taskbar, Windows)
  crates/os-app/assets/erosstudio{,-nightly}.png   256 px (Linux window icon, desktop entry)
  crates/os-app/assets/erosstudio{,-nightly}.icns  16..512 px with Retina (@2x) sizes (macOS)
  crates/os-app/assets/icons/hicolor/<n>x<n>/apps/erosstudio.png   16, 22, 24, 32, 48, 64, 128, 256, 512 (Linux)
  crates/os-app/assets/icons/hicolor/<n>x<n>/mimetypes/application-x-eros-project.png and ...-eros-audio.png
                                                   document icons: a page with the logo's seal (.eros, .eaudio)
The nightly files are copies: the fork has no separate nightly mark yet. The macOS `.car` asset catalogs need Xcode's
actool and are not rebuilt here.
"""
import os

from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
ASSETS = os.path.join(ROOT, "crates", "os-app", "assets")
SRC = os.path.join(ROOT, "assets", "icon", "eros-studio-logo.png")
TILE = (100, 100, 924, 924)  # the rounded tile inside the 1024 px square
RADIUS = 0.235  # its corner radius, as a share of its side


def tile():
    im = Image.open(SRC).convert("RGB").crop(TILE).resize((1024, 1024), Image.LANCZOS)
    mask = Image.new("L", (4096, 4096), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, 4095, 4095), radius=int(4096 * RADIUS), fill=255)
    out = im.convert("RGBA")
    out.putalpha(mask.resize((1024, 1024), Image.LANCZOS))
    return out


def doc(base, label, accent):
    """A document icon: a page with a folded corner, the logo's seal low on it and the file kind in `accent`."""
    s = 1024
    page = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(page)
    x0, y0, x1, y1, fold = 170, 60, 854, 964, 190
    d.polygon([(x0, y0), (x1 - fold, y0), (x1, y0 + fold), (x1, y1), (x0, y1)], fill=(28, 31, 38, 255), outline=(90, 96, 112, 255))
    d.line([(x0, y0), (x1 - fold, y0), (x1, y0 + fold), (x1, y1), (x0, y1), (x0, y0)], fill=(110, 118, 136, 255), width=10, joint="curve")
    d.polygon([(x1 - fold, y0), (x1 - fold, y0 + fold), (x1, y0 + fold)], fill=(52, 57, 70, 255))
    seal = base.resize((440, 440), Image.LANCZOS)
    page.alpha_composite(seal, ((s - 440) // 2, 330))
    try:
        font = ImageFont.load_default(size=70)
    except TypeError:
        font = ImageFont.load_default()
    w = int(d.textlength(label, font=font))
    d.rounded_rectangle((x0 + 60, 170, x0 + 60 + w + 60, 270), radius=30, fill=accent)
    d.text((x0 + 90, 184), label, fill=(255, 255, 255, 255), font=font)
    return page


def save_icons(base):
    os.makedirs(ASSETS, exist_ok=True)
    ico_sizes = (256, 128, 64, 48, 40, 32, 24, 20, 16)
    imgs = [base.resize((s, s), Image.LANCZOS) for s in ico_sizes]
    for name in ("erosstudio", "erosstudio-nightly"):
        imgs[0].save(os.path.join(ASSETS, name + ".ico"), sizes=[(s, s) for s in ico_sizes], append_images=imgs[1:])
        imgs[0].save(os.path.join(ASSETS, name + ".png"))
        # PIL writes every size up to the largest given (@2x ones come from the 1024 px source).
        base.save(os.path.join(ASSETS, name + ".icns"), sizes=[(16, 16), (32, 32), (64, 64), (128, 128), (256, 256), (512, 512), (1024, 1024)])
    for n in (16, 22, 24, 32, 48, 64, 128, 256, 512):
        d = os.path.join(ASSETS, "icons", "hicolor", f"{n}x{n}", "apps")
        os.makedirs(d, exist_ok=True)
        base.resize((n, n), Image.LANCZOS).save(os.path.join(d, "erosstudio.png"))
    for mime, label, accent in (("application-x-eros-project", "EROS", (255, 46, 76, 255)), ("application-x-eros-audio", "EAUDIO", (124, 77, 255, 255))):
        page = doc(base, label, accent)
        for n in (16, 22, 24, 32, 48, 64, 128, 256, 512):
            d = os.path.join(ASSETS, "icons", "hicolor", f"{n}x{n}", "mimetypes")
            os.makedirs(d, exist_ok=True)
            page.resize((n, n), Image.LANCZOS).save(os.path.join(d, mime + ".png"))


if __name__ == "__main__":
    save_icons(tile())
