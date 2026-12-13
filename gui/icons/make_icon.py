"""Draws icons/source.png (1024x1024), the app icon: a honeycomb on a dark tile.
Regenerate the platform icons from it with:  cargo tauri icon icons/source.png"""
import math, struct, zlib

N = 1024
def clamp(x): return 0.0 if x < 0 else 1.0 if x > 1 else x

def rrect(x, y, cx, cy, hw, hh, r):          # signed distance, rounded rectangle
    qx, qy = abs(x - cx) - hw + r, abs(y - cy) - hh + r
    return math.hypot(max(qx, 0), max(qy, 0)) + min(max(qx, qy), 0) - r

S3 = math.sqrt(3) / 2
NORMALS = [(1, 0), (0.5, S3), (-0.5, S3)]     # pointy-top hexagon edge normals
def hexd(x, y, cx, cy, R):
    a = R * S3
    return max(abs((x - cx) * nx + (y - cy) * ny) for nx, ny in NORMALS) - a

R, GAP = 112, 20
step = 2 * R * S3 + GAP                       # centre-to-centre distance
c = N / 2
cells = [(c, c, (255, 196, 32))]
for k in range(6):
    ang = math.radians(60 * k)
    shade = (247, 178, 10) if k % 2 else (232, 150, 0)
    cells.append((c + step * math.cos(ang), c + step * math.sin(ang), shade))

top, bot = (58, 45, 32), (28, 22, 16)
rows = []
for y in range(N):
    t = y / N
    bg = tuple(top[i] + (bot[i] - top[i]) * t for i in range(3))
    row = bytearray([0])
    for x in range(N):
        px, py = x + 0.5, y + 0.5
        a = clamp(0.5 - rrect(px, py, c, c, 412, 412, 92))
        col = bg
        if a > 0:
            for cx, cy, shade in cells:
                d = hexd(px, py, cx, cy, R)
                if d < 1:
                    k = clamp(0.5 - d)
                    # a soft top-light: brighter toward the top of each cell
                    lift = 1.0 + 0.10 * clamp((cy - py) / R)
                    sc = tuple(min(255, s * lift) for s in shade)
                    col = tuple(col[i] * (1 - k) + sc[i] * k for i in range(3))
                    break
        row += bytes((int(col[0]), int(col[1]), int(col[2]), int(a * 255 + 0.5)))
    rows.append(bytes(row))

def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", N, N, 8, 6, 0, 0, 0)) \
      + chunk(b"IDAT", zlib.compress(b"".join(rows), 9)) + chunk(b"IEND", b"")
open("icons/source.png", "wb").write(png)
print("wrote icons/source.png")
