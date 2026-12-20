"""Validate and compare generated/approved ICO pixels without replacing either file."""
import io
import runpy
import struct
import sys
from pathlib import Path
from PIL import Image

verify = runpy.run_path(str(Path(__file__).with_name("verify-native-release.py")))
approved = verify["ico_frames"]((verify["ROOT"] / "resources/app.ico").read_bytes())
generated = verify["ico_frames"](Path(sys.argv[1]).read_bytes())


def image(frame):
    metadata, data = frame
    return Image.open(io.BytesIO(struct.pack("<HHH", 0, 1, 1) + metadata + struct.pack("<I", 22) + data)).convert("RGBA")


for size in sorted(approved):
    first, second = image(approved[size]), image(generated[size])
    different = sum(a != b for a, b in zip(first.get_flattened_data(), second.get_flattened_data()))
    print(f"{size}: pixels different={different}/{size*size}, encoding identical={approved[size] == generated[size]}")
