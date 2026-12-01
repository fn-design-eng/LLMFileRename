#!/usr/bin/env python3
"""LLMFileRename のアプリアイコンを描画する（案3: フォルダ＋書き換え矢印）。

描画内容:
  黄色いフォルダ、その手前の白い名札 2 枚（上: 灰色の線 = 元の名前、
  下: 濃紺の線 = 書き換え後の名前）、右側の赤い曲がり矢印（上の名札から
  下の名札へ回り込む）。背景は透明。
  16/24/32 px は線を太くし要素を減らした簡略版を描く。

使い方（リポジトリのルートで実行。Pillow が必要）:
  1. python tools/make_icon.py
       src-tauri/icons/source/icon-<px>.png（16〜1024）を描画し、
       icon.ico・32x32.png・128x128.png・128x128@2x.png を書き出す。
  2. npx tauri icon src-tauri/icons/source/icon-1024.png -o src-tauri/icons
       Tauri 用の一式を生成する（icon.ico 等が上書きされる）。
       不要な Android/iOS 用のファイル・フォルダは削除してよい。
  3. python tools/make_icon.py
       tauri icon が上書きした icon.ico 等を、手描きの簡略版に描き直す。
"""

from __future__ import annotations

import io
import math
import struct
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ICON_DIR = ROOT / "src-tauri" / "icons"
SOURCE_DIR = ICON_DIR / "source"

RENDER_SIZES = [16, 24, 32, 48, 64, 128, 256, 1024]
ICO_SIZES = [16, 24, 32, 48, 64, 256]

FOLDER_FRONT = (240, 208, 96, 255)  # #f0d060
FOLDER_BACK = (214, 170, 58, 255)
INK = (12, 12, 12, 255)
WHITE = (255, 255, 255, 255)
GRAY = (140, 140, 140, 255)
NAVY = (10, 36, 106, 255)  # #0a246a
RED = (192, 0, 0, 255)  # #c00000


def _supersample(px: int) -> int:
    return 4 if px <= 256 else 2


def render(px: int) -> Image.Image:
    """px x px の透明背景アイコンを描く。単位座標 (0-1) で図形を定義する。"""
    s = _supersample(px)
    w = px * s
    small = px <= 32
    tiny = px <= 16

    def pt(x: float, y: float) -> tuple[float, float]:
        return (x * w, y * w)

    def pts(seq):
        return [pt(x, y) for x, y in seq]

    img = Image.new("RGBA", (w, w), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)

    # 輪郭線・名札の線の太さ（キャンバス上の px）。小さいほど太くする。
    if tiny:
        ink_u, line_u, arrow_u = 0.085, 0.10, 0.11
    elif small:
        ink_u, line_u, arrow_u = 0.06, 0.075, 0.085
    else:
        ink_u, line_u, arrow_u = 0.014, 0.042, 0.05
    ink = max(ink_u * w, 1.5 * s)
    line_w = max(line_u * w, 1.5 * s)
    arrow_w = max(arrow_u * w, 2.0 * s)

    def stroke_path(points, width, color, round_joints=True):
        p = pts(points)
        d.line(p, fill=color, width=round(width), joint="curve")
        r = width / 2
        ends = [p[0], p[-1]] if not round_joints else p
        for x, y in ends:
            d.ellipse([x - r, y - r, x + r, y + r], fill=color)

    def polygon(points, fill, width=ink):
        p = pts(points)
        d.polygon(p, fill=fill)
        closed = points + [points[0]]
        stroke_path(closed, width, INK)

    # フォルダ（奥の板 → 手前の板）
    folder_back = [
        (0.06, 0.26), (0.12, 0.22), (0.32, 0.22), (0.36, 0.30),
        (0.70, 0.30), (0.70, 0.80), (0.06, 0.80),
    ]
    folder_front = [(0.06, 0.42), (0.70, 0.42), (0.70, 0.80), (0.06, 0.80)]
    polygon(folder_back, FOLDER_BACK)
    polygon(folder_front, FOLDER_FRONT)

    # 名札 2 枚（フォルダの手前）
    def tag(x0, y0, x1, y1, line_y, lx0, lx1, color):
        polygon([(x0, y0), (x1, y0), (x1, y1), (x0, y1)], WHITE, width=ink * 0.8)
        if color is not None:
            stroke_path([(lx0, line_y), (lx1, line_y)], line_w, color)

    # 上の名札: 灰色の線 = 書き換え前の名前（16px では要素を減らして線を省く）
    tag(0.20, 0.28, 0.58, 0.50, 0.39, 0.27, 0.51, None if tiny else GRAY)
    # 下の名札: 濃紺の線 = 書き換え後の名前
    tag(0.30, 0.48, 0.66, 0.72, 0.60, 0.37, 0.59, NAVY)

    # 赤い曲がり矢印（上の名札 → 下の名札）
    p0, c1, c2, p3 = (0.60, 0.40), (0.98, 0.34), (0.98, 0.68), (0.69, 0.64)

    def bezier(t: float) -> tuple[float, float]:
        a = (1 - t) ** 3
        b = 3 * (1 - t) ** 2 * t
        c = 3 * (1 - t) * t**2
        e = t**3
        return (
            a * p0[0] + b * c1[0] + c * c2[0] + e * p3[0],
            a * p0[1] + b * c1[1] + c * c2[1] + e * p3[1],
        )

    # 曲線は法線方向にオフセットした多角形で塗る（線分を重ねると筋が出るため）
    curve = [bezier(i / 160) for i in range(161)]
    half = arrow_w / 2
    left, right = [], []
    for i, (x, y) in enumerate(curve):
        a = curve[max(i - 1, 0)]
        b = curve[min(i + 1, len(curve) - 1)]
        tx, ty = b[0] - a[0], b[1] - a[1]
        tn = math.hypot(tx, ty) or 1.0
        nx, ny = -ty / tn * half, tx / tn * half
        left.append((x * w + nx, y * w + ny))
        right.append((x * w - nx, y * w - ny))
    d.polygon(left + right[::-1], fill=RED)
    for ex, ey in (curve[0], curve[-1]):
        cx, cy = ex * w, ey * w
        d.ellipse([cx - half, cy - half, cx + half, cy + half], fill=RED)

    # 矢じり（先端は p3）
    ux, uy = p3[0] - c2[0], p3[1] - c2[1]
    norm = math.hypot(ux, uy)
    ux, uy = ux / norm, uy / norm
    head_len = 0.17 if small else 0.11
    head_half = 0.12 if small else 0.075
    if tiny:
        head_len, head_half = 0.20, 0.14
    bx, by = p3[0] - ux * head_len, p3[1] - uy * head_len
    px_, py_ = -uy, ux
    head = [
        p3,
        (bx + px_ * head_half, by + py_ * head_half),
        (bx - px_ * head_half, by - py_ * head_half),
    ]
    d.polygon(pts(head), fill=RED)

    return img.resize((px, px), Image.Resampling.LANCZOS)


def write_ico(path: Path, images: list[Image.Image]) -> None:
    """PNG 格納の ICO を書く（各サイズを個別に描いた画像をそのまま使う）。"""
    blobs = []
    for im in images:
        buf = io.BytesIO()
        im.save(buf, "PNG")
        blobs.append(buf.getvalue())

    header = struct.pack("<HHH", 0, 1, len(images))
    entries = b""
    offset = 6 + 16 * len(images)
    for im, data in zip(images, blobs):
        w, h = im.size
        entries += struct.pack(
            "<BBBBHHII",
            0 if w >= 256 else w,
            0 if h >= 256 else h,
            0,
            0,
            1,
            32,
            len(data),
            offset,
        )
        offset += len(data)
    path.write_bytes(header + entries + b"".join(blobs))


def main() -> None:
    SOURCE_DIR.mkdir(parents=True, exist_ok=True)
    rendered = {px: render(px) for px in RENDER_SIZES}
    for px, im in rendered.items():
        im.save(SOURCE_DIR / f"icon-{px}.png")

    write_ico(ICON_DIR / "icon.ico", [rendered[px] for px in ICO_SIZES])
    rendered[32].save(ICON_DIR / "32x32.png")
    rendered[128].save(ICON_DIR / "128x128.png")
    rendered[256].save(ICON_DIR / "128x128@2x.png")
    print(f"written: {SOURCE_DIR}")
    print(f"written: {ICON_DIR / 'icon.ico'} (sizes {ICO_SIZES})")


if __name__ == "__main__":
    main()
