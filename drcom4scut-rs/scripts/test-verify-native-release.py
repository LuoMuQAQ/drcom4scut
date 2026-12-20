"""Negative release validation using isolated copies of finished artifacts."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZipFile
from hashlib import sha256
import runpy


def main(release, payload, scratch):
    verifier = Path(__file__).with_name("verify-native-release.py")
    contract = runpy.run_path(str(verifier))
    gui, setup, sums, archive = (contract[key] for key in ("GUI_NAME", "SETUP_NAME", "SUMS_NAME", "ZIP_NAME"))

    def negative(name, mutate, message):
        with tempfile.TemporaryDirectory(prefix=f"negative-{name}-", dir=scratch) as tmp:
            dest, files = Path(tmp) / "release", Path(tmp) / "payload"
            shutil.copytree(release, dest)
            shutil.copytree(payload, files)
            mutate(dest, files)
            interpreter = [sys.executable] + (["-O"] if sys.flags.optimize else [])
            result = subprocess.run(interpreter + [str(verifier), str(dest), str(files)], capture_output=True, text=True)
            if result.returncode == 0 or message not in result.stderr:
                raise SystemExit(f"FAIL {name}: {result.returncode}\n{result.stdout}\n{result.stderr}")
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

    def mixed(dest, _):
        shutil.copyfile(dest / gui, dest / "TideLink-old.exe")

    def duplicate(dest, _):
        with ZipFile(dest / archive, "a") as zipped:
            name = zipped.namelist()[0]
            zipped.writestr(name, zipped.read(name))

    def missing(dest, _):
        (dest / archive).unlink()

    def stale_readme(dest, _):
        path = dest / archive
        with ZipFile(path) as zipped:
            files = {entry.filename: zipped.read(entry) for entry in zipped.infolist()}
        base = next(iter(files)).split("/")[0] + "/"
        files[base + "README.txt"] = b"stale readme"
        files[base + "SHA256SUMS.txt"] = ("\n".join(f"{sha256(data).hexdigest()}  {name[len(base):]}" for name, data in files.items() if name != base + "SHA256SUMS.txt") + "\n").encode("ascii")
        with ZipFile(path, "w") as zipped:
            for name, data in files.items():
                zipped.writestr(name, data)
        (dest / sums).write_text("\n".join(f"{sha256((dest / name).read_bytes()).hexdigest()}  {name}" for name in (gui, setup, archive)) + "\n", "ascii")

    def refresh_sums(dest):
        (dest / sums).write_text("\n".join(f"{sha256((dest / name).read_bytes()).hexdigest()}  {name}" for name in (gui, setup, archive)) + "\n", "ascii")

    def altered_gui(dest, files, resource_type, old, new):
        path = dest / gui
        original = path.read_bytes()
        resource = contract["read_resource"](path, resource_type, 1)
        if old not in resource or len(old) != len(new):
            raise SystemExit("Cannot construct targeted resource tamper")
        altered = original.replace(resource, resource.replace(old, new, 1), 1)
        path.write_bytes(altered)
        (files / "drcom4scutGUI.exe").write_bytes(altered)
        setup_path = dest / setup
        setup_path.write_bytes(setup_path.read_bytes().replace(original, altered, 1))
        refresh_sums(dest)

    def bad_brand(dest, files):
        altered_gui(dest, files, 24, b"<description>TideLink</description>", b"<description>WrongApp</description>")

    def bad_version(dest, files):
        altered_gui(dest, files, 16, "TideLink".encode("utf-16-le"), "WrongApp".encode("utf-16-le"))

    def bad_setup_icon(dest, _):
        import struct
        path = dest / setup
        group = contract["read_resource"](path, 14, 1)
        identifier = struct.unpack_from("<H", group, 18)[0]
        frame = contract["read_resource"](path, 3, identifier)
        data = path.read_bytes()
        # Only the outer .rsrc section, never an embedded GUI's icon.
        pe = struct.unpack_from("<I", data, 60)[0]
        count = struct.unpack_from("<H", data, pe + 6)[0]
        table = pe + 24 + struct.unpack_from("<H", data, pe + 20)[0]
        for index in range(count):
            entry = table + index * 40
            if data[entry:entry + 8].rstrip(b"\0") == b".rsrc":
                length, offset = struct.unpack_from("<II", data, entry + 16)
                section = data[offset:offset + length]
                if frame not in section:
                    raise SystemExit("outer Setup icon not found")
                changed = bytearray(frame)
                changed[-1] ^= 1
                path.write_bytes(data[:offset] + section.replace(frame, changed, 1) + data[offset + length:])
                refresh_sums(dest)
                return
        raise SystemExit("Setup .rsrc not found")

    negative("stale-setup", stale, "missing or duplicate Setup payload")
    negative("unexpected-pe", extra_pe, "unexpected nested PE")
    negative("checksum", wrong_hash, "checksum mismatch")
    negative("portable-core", unexpected_zip, "bad Portable entries")
    negative("driver-import", wrong_import, "unexpected runtime import")
    negative("mixed-version", mixed, "unexpected or missing release entries")
    negative("missing-zip", missing, "unexpected or missing release entries")
    negative("duplicate-entry", duplicate, "bad Portable entries")
    negative("stale-readme", stale_readme, "stale Portable README")
    negative("manifest-brand", bad_brand, "bad manifest brand")
    negative("version-brand", bad_version, "bad VERSIONINFO")
    negative("setup-icon", bad_setup_icon, "stale PE icon frame")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit("Usage: test-verify-native-release.py RELEASE PAYLOAD SCRATCH")
    main(*map(Path, sys.argv[1:]))
