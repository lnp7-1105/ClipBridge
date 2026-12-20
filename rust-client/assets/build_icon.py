#!/usr/bin/env python3
"""Build all Windows icon layers directly from the master SVG using librsvg."""
import pathlib
import struct
import subprocess
from PIL import Image
from io import BytesIO

HERE = pathlib.Path(__file__).resolve().parent
SIZES = (16, 20, 24, 32, 40, 48, 64, 128, 256)


def render(size):
    png = subprocess.check_output([
        "rsvg-convert", "-w", str(size), "-h", str(size), HERE / "clipbridge.svg"
    ])
    if struct.unpack_from(">II", png, 16) != (size, size):
        raise ValueError(f"unexpected image dimensions for {size}px")
    return png


def main():
    frames = [render(size) for size in SIZES]
    offset = 6 + len(SIZES) * 16
    entries = bytearray()
    for size, frame in zip(SIZES, frames):
        entries.extend(struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0,
                                   1, 32, len(frame), offset))
        offset += len(frame)
    ico = struct.pack("<HHH", 0, 1, len(SIZES)) + entries + b"".join(frames)
    (HERE / "clipbridge.ico").write_bytes(ico)
    for name, frame in (("clipbridge-preview.png", frames[-1]),
                        ("clipbridge-preview-16.png", frames[0])):
        image = Image.open(BytesIO(frame)).convert("RGBA")
        background = Image.new("RGBA", image.size, "#edf4f1")
        background.alpha_composite(image)
        background.convert("RGB").save(HERE / name)


if __name__ == "__main__":
    main()
