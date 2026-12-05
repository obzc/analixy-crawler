"""Generates icon.png (1024), logo.svg, AppIcon.icns and icon.ico next to this file. Stdlib only; needs macOS sips/iconutil."""
import math, pathlib, struct, subprocess, tempfile, zlib

HERE = pathlib.Path(__file__).parent
N = 1024

def segment(px, py, ax, ay, bx, by):
    dx, dy = bx - ax, by - ay
    t = max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)))
    return math.hypot(px - ax - t * dx, py - ay - t * dy)

def cover(d):  # signed distance -> antialiased coverage
    return max(0.0, min(1.0, 0.5 - d))

# Logo: a spider (the crawler). The same numbers feed the PNG and the SVG.
PRIMARY = (0x24, 0x63, 0xEB)
HEAD, ABDOMEN = (512, 418, 66), (512, 580, 112)  # x, y, radius
STROKE = 40
# Right-hand legs as hip -> knee -> foot; the left side is mirrored.
RIGHT_LEGS = (
    ((540, 430), (640, 342), (626, 212)),
    ((552, 470), (710, 412), (790, 300)),
    ((552, 510), (718, 548), (800, 672)),
    ((540, 545), (650, 656), (650, 806)),
)
LEGS = RIGHT_LEGS + tuple(tuple((1024 - x, y) for x, y in leg) for leg in RIGHT_LEGS)

rows = bytearray()
for y in range(N):
    rows.append(0)
    for x in range(N):
        px, py = x + 0.5, y + 0.5
        # rounded square, 824 px with 185 px radius (macOS icon grid)
        qx, qy = abs(px - 512) - 227, abs(py - 512) - 227
        box = math.hypot(max(qx, 0), max(qy, 0)) + min(max(qx, qy), 0) - 185
        legs = min(segment(px, py, *a, *b) for leg in LEGS for a, b in zip(leg, leg[1:])) - STROKE / 2
        body = min(math.hypot(px - cx, py - cy) - r for cx, cy, r in (HEAD, ABDOMEN))
        white = cover(min(legs, body))
        color = [c + (255 - c) * white for c in PRIMARY]
        rows += bytes([round(c) for c in color] + [round(255 * cover(box))])

path = "".join("M" + "L".join(f"{x} {y}" for x, y in leg) for leg in LEGS)
circles = "".join(f'<circle cx="{x}" cy="{y}" r="{r}" fill="#fff"/>' for x, y, r in (HEAD, ABDOMEN))
(HERE / "logo.svg").write_text(
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="100 100 824 824">'
    '<rect x="100" y="100" width="824" height="824" rx="185" fill="#2463EB"/>'
    f'<path d="{path}" fill="none" stroke="#fff" stroke-width="{STROKE}" '
    'stroke-linecap="round" stroke-linejoin="round"/>'
    f'{circles}</svg>\n')

def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

master = HERE / "icon.png"
master.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", N, N, 8, 6, 0, 0, 0))
                   + chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b""))

def resize(size, out):
    subprocess.run(["sips", "-z", str(size), str(size), str(master), "--out", str(out)], check=True, capture_output=True)

resize(256, HERE / "logo-256.png")

with tempfile.TemporaryDirectory() as tmp:
    iconset = pathlib.Path(tmp) / "AppIcon.iconset"
    iconset.mkdir()
    for size in (16, 32, 128, 256, 512):
        resize(size, iconset / f"icon_{size}x{size}.png")
        resize(size * 2, iconset / f"icon_{size}x{size}@2x.png")
    subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(HERE / "AppIcon.icns")], check=True)
    images = []
    for size in (16, 24, 32, 48, 64, 128, 256):
        out = pathlib.Path(tmp) / f"{size}.png"
        resize(size, out)
        images.append((size % 256, out.read_bytes()))

offset = 6 + 16 * len(images)
directory, body = struct.pack("<HHH", 0, 1, len(images)), b""
for size, data in images:
    directory += struct.pack("<BBBBHHII", size, size, 0, 0, 1, 32, len(data), offset + len(body))
    body += data
(HERE / "icon.ico").write_bytes(directory + body)
