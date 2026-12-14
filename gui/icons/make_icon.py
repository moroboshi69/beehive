"""Draws the Beehive logo: a 16x16 pixel bee shaped like a handheld game console (a screen
with a face, two black stripes, wings and antennae) on a honey-cream tile.

Writes icons/source.png (1024x1024, the app icon) and ui/logo.svg (the same picture for
the window). Regenerate the platform icons from the PNG with:
    cargo tauri icon icons/source.png
Run from the gui folder:  python3 icons/make_icon.py
"""
import struct, zlib

INK, HONEY, WING, WING_EDGE, MOUTH, SCREEN = "#2b1d0e", "#f6b40f", "#eaf6ff", "#7fb8dc", "#d98c00", "#fffaf0"
TILE = "#fff3d6"
N = 16


def ellipse(cx, cy, rx, ry):
    return lambda x, y: ((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2 <= 1


def rect(x0, y0, x1, y1):
    return lambda x, y: x0 <= x <= x1 + 1 and y0 <= y <= y1 + 1


def rounded(x0, y0, x1, y1):
    r = rect(x0, y0, x1, y1)
    return lambda x, y: r(x, y) and not ((x < x0 + 1 or x > x1) and (y < y0 + 1 or y > y1))


def pixels():
    """The 16x16 picture: a grid of colours (None where it's see-through)."""
    wings = (lambda a, b: lambda x, y: a(x, y) or b(x, y))(ellipse(1.8, 6, 1.9, 1.7), ellipse(14.2, 6, 1.9, 1.7))
    # (inside test, fill, outline or None, fill by row or None); later layers on top.
    layers = [
        (wings, WING, WING_EDGE, None),
        (rounded(3, 2, 12, 14), HONEY, INK, lambda y: INK if y in (10, 12) else HONEY),
        (rect(5, 4, 10, 7), SCREEN, None, None),
    ]
    g = [[None] * N for _ in range(N)]
    for test, fill, outline, by_row in layers:
        inside = lambda x, y: 0 <= x < N and 0 <= y < N and test(x + 0.5, y + 0.5)
        for y in range(N):
            for x in range(N):
                if inside(x, y):
                    edge = outline and not all(inside(x + dx, y + dy) for dx, dy in ((-1, 0), (1, 0), (0, -1), (0, 1)))
                    g[y][x] = outline if edge else (by_row(y) if by_row else fill)
    dots = [(6, 5, INK), (9, 5, INK), (7, 7, MOUTH), (8, 7, MOUTH),  # eyes, smile
            (5, 1, INK), (4, 0, INK), (10, 1, INK), (11, 0, INK)]   # antennae
    for x, y, c in dots:
        g[y][x] = c
    return g


def rgb(h):
    return tuple(int(h[i:i + 2], 16) for i in (1, 3, 5))


def write_png(g):
    # 16 cells of 51 px: 816 px of art, as big as fits the 824 px tile (the wings nearly
    # touch its sides). The bee uses rows 0-14, so those 15 rows are centred.
    size, cell = 1024, 51
    off, off_y = (size - N * cell) // 2, (size - 15 * cell) // 2
    half, radius = 412, 92                     # the macOS icon tile
    c = size / 2
    rows = []
    for y in range(size):
        row = bytearray([0])
        for x in range(size):
            px, py = x + 0.5, y + 0.5
            qx, qy = abs(px - c) - half + radius, abs(py - c) - half + radius
            d = (max(qx, 0) ** 2 + max(qy, 0) ** 2) ** 0.5 + min(max(qx, qy), 0) - radius
            a = min(1.0, max(0.0, 0.5 - d))
            col = rgb(TILE)
            gx, gy = (x - off) // cell, (y - off_y) // cell
            if 0 <= gx < N and 0 <= gy < N and g[gy][gx]:
                col = rgb(g[gy][gx])
            row += bytes((*col, int(a * 255 + 0.5)))
        rows.append(bytes(row))

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(b"".join(rows), 9)) + chunk(b"IEND", b""))
    open("icons/source.png", "wb").write(png)


def write_svg(g):
    # One rect per run of same-coloured pixels in a row.
    parts = []
    for y in range(N):
        x = 0
        while x < N:
            c = g[y][x]
            if not c:
                x += 1
                continue
            end = x
            while end + 1 < N and g[y][end + 1] == c:
                end += 1
            parts.append(f'<rect x="{x}" y="{y}" width="{end - x + 1}" height="1" fill="{c}"/>')
            x = end + 1
    svg = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">'
           f'<rect x="2" y="2" width="60" height="60" rx="14" fill="{TILE}"/>'
           # 16 x 3.6 = 57.6 of the tile's 60, the 15 rows used centred, as in the PNG
           '<g transform="translate(3.2 5) scale(3.6)" shape-rendering="crispEdges">'
           + "".join(parts) + "</g></svg>\n")
    open("ui/logo.svg", "w").write(svg)


g = pixels()
write_png(g)
write_svg(g)
print("wrote icons/source.png and ui/logo.svg")
