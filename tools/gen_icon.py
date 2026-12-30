"""生成轻语清单的图标"羽毛勾":和轻语词典同一套做法(蓝色圆角底、白色圆头线、45 度的几何羽),
羽毛当作勾的长边。只用 Python 标准库。

用法:python tools/gen_icon.py
输出:crates/app/resources/{app,tray-dark,tray-light}.ico、docs/logo.svg;
加参数 --preview <文件.png> 时另画一张各尺寸的预览(要装 Pillow)。

- 16、20、24、32 像素逐像素画:勾的两笔是像素对角线,羽枝是竖线(向上)和横线(向右),都对齐像素网格。
- 40 及以上由同一组线段栅格化。
- 托盘用单色、无底色的版本:深色任务栏用白色,浅色任务栏用深色。
"""

import struct
import sys
import zlib
from pathlib import Path

BLUE, WHITE, DARK = (0x3B, 0x6C, 0xF6), (255, 255, 255), (0x1C, 0x1D, 0x21)
ROOT = Path(__file__).resolve().parent.parent

# 逐像素的规格:v 勾的拐点 (x, y),short 短边长,long 长边长,
# barbs [(离拐点多远, 长度)],w 勾的线宽,bw 羽枝的线宽,r 底色的圆角
PIXELS = {
    ("color", 16): dict(v=(6, 11), short=3, long=7, barbs=[(3, 3), (5, 2)], w=2, bw=1, r=3.5),
    ("color", 20): dict(v=(7, 13), short=4, long=9, barbs=[(3, 4), (5, 3), (7, 1)], w=2, bw=1, r=4.5),
    ("color", 24): dict(v=(9, 16), short=5, long=11, barbs=[(4, 4), (7, 3)], w=3, bw=2, r=5.5),
    ("color", 32): dict(v=(12, 22), short=7, long=15, barbs=[(5, 6), (8, 5), (11, 3)], w=3, bw=2, r=7),
    ("tray", 16): dict(v=(5, 12), short=5, long=10, barbs=[(3, 4), (5, 4), (7, 2)], w=2, bw=1, r=0),
    ("tray", 20): dict(v=(6, 15), short=6, long=13, barbs=[(4, 5), (6, 5), (8, 4), (10, 2)], w=2, bw=1, r=0),
    ("tray", 24): dict(v=(8, 18), short=8, long=15, barbs=[(5, 6), (8, 5), (11, 3)], w=3, bw=2, r=0),
    ("tray", 32): dict(v=(10, 24), short=10, long=21, barbs=[(6, 8), (9, 8), (12, 6), (15, 4)], w=3, bw=2, r=0),
}

# 64 网格上的线段
V = (24, 47.5)
SHORT, LONG = 12.5, 31
BARBS = [(8.5, 12), (15, 10.5), (21.5, 7)]
CHECK = [((V[0] - SHORT, V[1] - SHORT), V), (V, (V[0] + LONG, V[1] - LONG))]
FEATHER = []
for t, n in BARBS:
    p = (V[0] + t, V[1] - t)
    FEATHER += [(p, (p[0], p[1] - n)), (p, (p[0] + n, p[1]))]
# (缩放, 缩放中心, 勾的线宽, 羽枝的线宽)。托盘版没有底色,放大到占满
STYLE = {"color": (1.0, (33, 32.5), 4.8, 3.4), "tray": (1.3, (33, 32.5), 4.8, 3.4)}


def glyph_pixels(n, v, short, long, barbs, w, bw, **_):
    px = set()
    for k in range(w):
        for i in range(short + 1):
            px.add((v[0] - i, v[1] - i + k))
        for i in range(long + 1):
            px.add((v[0] + i, v[1] - i + k))
    # 线粗是往下加的,横枝从轴的下沿伸出,两边才一样长
    down = w - bw
    for t, length in barbs:
        for k in range(bw):
            for i in range(1, length + 1):
                px.add((v[0] + t + k, v[1] - t - i))
                px.add((v[0] + t + i + down, v[1] - t + k + down))
    return {(x, y) for x, y in px if 0 <= x < n and 0 <= y < n}


def in_round_rect(x, y, n, r):
    cx, cy = min(max(x, r), n - r), min(max(y, r), n - r)
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def pixel_rgba(kind, n, fg):
    spec = PIXELS[(kind, n)]
    glyph = glyph_pixels(n, **spec)
    out = bytearray()
    for y in range(n):
        for x in range(n):
            if (x, y) in glyph:
                out += bytes((*fg, 255))
            elif kind == "color":
                hit = sum(in_round_rect(x + (i + 0.5) / 4, y + (j + 0.5) / 4, n, spec["r"]) for i in range(4) for j in range(4))
                out += bytes((*BLUE, round(hit / 16 * 255)))
            else:
                out += b"\0\0\0\0"
    return bytes(out)


def vector_rgba(kind, n, fg):
    scale, (cx, cy), sw, bw = STYLE[kind]
    tf = lambda p: (32 + (p[0] - cx) * scale, 32 + (p[1] - cy) * scale)
    segs = [(tf(a), tf(b), (w * scale / 2) ** 2) for part, w in ((CHECK, sw), (FEATHER, bw)) for a, b in part]

    def in_glyph(x, y):
        for (ax, ay), (bx, by), half in segs:
            dx, dy = bx - ax, by - ay
            t = max(0.0, min(1.0, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)))
            if (x - ax - t * dx) ** 2 + (y - ay - t * dy) ** 2 <= half:
                return True
        return False

    out, k, ss = bytearray(), 64 / n, 4
    for py in range(n):
        for px in range(n):
            g = b = 0
            for i in range(ss):
                for j in range(ss):
                    x, y = (px + (i + 0.5) / ss) * k, (py + (j + 0.5) / ss) * k
                    if in_glyph(x, y):
                        g += 1
                    elif kind == "color" and in_round_rect(x, y, 64, 14):
                        b += 1
            if g + b == 0:
                out += b"\0\0\0\0"
            else:
                out += bytes((*(round((f * g + c * b) / (g + b)) for f, c in zip(fg, BLUE)), round((g + b) / ss**2 * 255)))
    return bytes(out)


def rgba(kind, n, fg):
    return (pixel_rgba if (kind, n) in PIXELS else vector_rgba)(kind, n, fg)


def png(n, data):
    raw = b"".join(b"\0" + data[y * n * 4 : (y + 1) * n * 4] for y in range(n))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    head = struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def ico(images):
    entries, data, start = b"", b"", 6 + 16 * len(images)
    for n, p in images:
        entries += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(p), start + len(data))
        data += p
    return struct.pack("<HHH", 0, 1, len(images)) + entries + data


def svg():
    (_, (cx, cy), sw, bw) = STYLE["color"]
    path = lambda part: "".join(f"M{a[0]:g} {a[1]:g}L{b[0]:g} {b[1]:g}" for a, b in part)
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#3B6CF6"/>'
        f'<g transform="translate({32 - cx:g} {32 - cy:g})" stroke="#FFFFFF" stroke-linecap="round" stroke-linejoin="round" fill="none">'
        f'<path stroke-width="{sw}" d="{path(CHECK)}"/><path stroke-width="{bw}" d="{path(FEATHER)}"/></g></svg>\n'
    )


SETS = {
    "app.ico": ("color", WHITE, (16, 20, 24, 32, 40, 48, 64, 128, 256)),
    "tray-dark.ico": ("tray", WHITE, (16, 20, 24, 32, 40, 48)),
    "tray-light.ico": ("tray", DARK, (16, 20, 24, 32, 40, 48)),
}


def preview(path):
    from PIL import Image

    sheet = Image.new("RGB", (1500, 900), (244, 245, 247))
    y = 10
    for name, (kind, fg, sizes) in SETS.items():
        bg = Image.new("RGB", (1500, 215), (32, 32, 32) if name == "tray-dark.ico" else (243, 243, 243))
        sheet.paste(bg, (0, y - 5))
        x = 10
        for n in sizes:
            im = Image.frombytes("RGBA", (n, n), rgba(kind, n, fg))
            big = im.resize((n * 6, n * 6), 0) if n <= 32 else im
            for q in (im, big) if n <= 32 else (im,):
                sheet.paste(q, (x, y), q)
                x += q.width + 12
        y += 270 if name == "app.ico" else 220
    sheet.save(path)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--preview":
        preview(sys.argv[2])
        sys.exit()
    for name, (kind, fg, sizes) in SETS.items():
        (ROOT / "crates/app/resources" / name).write_bytes(ico([(n, png(n, rgba(kind, n, fg))) for n in sizes]))
    (ROOT / "docs/logo.svg").write_text(svg(), encoding="utf-8")
    print("已生成", "、".join(SETS), "和 docs/logo.svg")
