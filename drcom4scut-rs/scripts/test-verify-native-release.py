"""Negative release validation using isolated copies of finished artifacts."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZipFile


def main(release, payload, scratch):
    verifier = Path(__file__).with_name("verify-native-release.py")
    gui = next(release.glob("drcom4scutGUI-*.exe")).name
    setup = next((release / "setup").glob("*.exe")).relative_to(release)
    sums = next(release.glob("SHA256SUMS-native-*.txt")).name
    archive = next(release.glob("*.zip")).name

    def negative(name, mutate, message):
        with tempfile.TemporaryDirectory(prefix=f"negative-{name}-", dir=scratch) as tmp:
            dest, files = Path(tmp) / "release", Path(tmp) / "payload"
            shutil.copytree(release, dest)
            shutil.copytree(payload, files)
            mutate(dest, files)
            result = subprocess.run([sys.executable, str(verifier), str(dest), str(files)], capture_output=True, text=True)
            assert result.returncode != 0 and message in result.stderr, (name, result.stdout, result.stderr)
            print(f"PASS {name}: {message}")

    def stale(dest, files):
        image = dest / setup
        data = image.read_bytes()
        embedded = (files / "drcom4scutGUI.exe").read_bytes()
        changed = bytearray(embedded)
        changed[-1] ^= 1
        image.write_bytes(data.replace(embedded, changed, 1))

    def extra_pe(dest, files):
        image = dest / gui
        image.write_bytes(image.read_bytes() + (files / "uninstall.exe").read_bytes())
        shutil.copyfile(image, files / "drcom4scutGUI.exe")

    def wrong_hash(dest, _):
        image = dest / sums
        text = image.read_text("ascii")
        image.write_text(("0" if text[0] != "0" else "1") + text[1:], "ascii")

    def unexpected_zip(dest, _):
        with ZipFile(dest / archive, "a") as zipped:
            folder = zipped.namelist()[0].split("/")[0]
            zipped.writestr(f"{folder}/drcom4scut.exe", b"unexpected")

    def wrong_import(dest, files):
        image = dest / gui
        data = image.read_bytes()
        # Replace a real PE import name, with equal length including NUL.
        for original in (b"KERNEL32.dll\0", b"kernel32.dll\0", b"KERNEL32.DLL\0"):
            if original in data:
                break
        else:
            raise AssertionError("kernel32 import not found")
        replacement = b"Packet.dll\0".ljust(len(original), b"\0")
        image.write_bytes(data.replace(original, replacement))
        shutil.copyfile(image, files / "drcom4scutGUI.exe")

    negative("stale-setup", stale, "missing or duplicate Setup payload")
    negative("unexpected-pe", extra_pe, "unexpected nested PE")
    negative("checksum", wrong_hash, "checksum mismatch")
    negative("portable-core", unexpected_zip, "bad Portable entries")
    negative("driver-import", wrong_import, "unexpected runtime import")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit("Usage: test-verify-native-release.py RELEASE PAYLOAD SCRATCH")
    main(*map(Path, sys.argv[1:]))
