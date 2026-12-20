"""Writes the editor check's test picture: usage editor-fixture.py OUT.png [WIDTH HEIGHT].

A blue-to-teal gradient with a white card, a black stripe pattern and four colored squares, so marks, redactions and
crops are easy to see and every area has known pixels. Made-up data only.
"""
import struct
import sys
import zlib


def pixel(x, y, w, h):
    r, g, b = 30 + 60 * x // w, 80 + 100 * y // h, 160 - 50 * x // w
    if w // 8 <= x < w * 5 // 8 and h // 6 <= y < h * 3 // 6:
        r = g = b = 245
        if (y // 6) % 2 == 0 and w // 6 <= x < w // 2:
            r = g = b = 20
    for i, c in enumerate(((220, 40, 40), (240, 200, 40), (40, 160, 70), (140, 50, 170))):
        x0 = w * (5 + i) // 10
        if x0 <= x < x0 + w // 12 and h * 3 // 4 <= y < h * 3 // 4 + h // 8:
            r, g, b = c
    return r, g, b


def main():
    out = sys.argv[1]
    w = int(sys.argv[2]) if len(sys.argv) > 2 else 1600
    h = int(sys.argv[3]) if len(sys.argv) > 3 else 900
    raw = b"".join(b"\0" + bytes(v for x in range(w) for v in pixel(x, y, w, h)) for y in range(h))

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b"")
    with open(out, "wb") as f:
        f.write(png)


if __name__ == "__main__":
    main()
