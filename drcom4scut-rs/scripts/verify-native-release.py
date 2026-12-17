"""Verify local Release artifacts without executing any of them (Windows, Python 3).

Usage: python scripts/verify-native-release.py RELEASE_DIR PAYLOAD_DIR
"""
import ctypes as c
from ctypes import wintypes as w
from hashlib import sha256
from pathlib import Path
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[1]
CORE_HASH = "21b56c6684ee6bcbf37e41479eaf999ff8d82afc5cc9adb1d5b57e3c2cc39b73"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def read_manifest(exe):
    kernel = c.WinDLL("kernel32", use_last_error=True)
    for name, restype, args in (
        ("LoadLibraryExW", w.HMODULE, (w.LPCWSTR, w.HANDLE, w.DWORD)),
        ("FindResourceW", w.HANDLE, (w.HMODULE, c.c_void_p, c.c_void_p)),
        ("SizeofResource", w.DWORD, (w.HMODULE, w.HANDLE)),
        ("LoadResource", w.HANDLE, (w.HMODULE, w.HANDLE)),
        ("LockResource", c.c_void_p, (w.HANDLE,)),
        ("FreeLibrary", w.BOOL, (w.HMODULE,)),
    ):
        fn = getattr(kernel, name)
        fn.restype, fn.argtypes = restype, args
    # DATAFILE | IMAGE_RESOURCE maps resources only; no executable entry point runs.
    module = kernel.LoadLibraryExW(str(exe.resolve()), None, 0x22)
    if not module:
        raise c.WinError(c.get_last_error())
    try:
        def resource(kind, number):
            res = kernel.FindResourceW(module, number, kind)
            require(res, f"missing resource {kind}/{number}: {exe}")
            size = kernel.SizeofResource(module, res)
            data = kernel.LockResource(kernel.LoadResource(module, res))
            require(size and data, f"unreadable resource {kind}/{number}: {exe}")
            return c.string_at(data, size)

        # Compare the actual shell resources, not a copy inside a Setup payload.
        ico = (ROOT / "resources/app.ico").read_bytes()
        group = resource(14, 1)  # RT_GROUP_ICON
        require(group[:6] == ico[:6] and len(group) == 6 + 7 * 14, f"wrong icon group: {exe}")
        for i, pixels in enumerate((256, 128, 64, 48, 32, 24, 16)):
            entry = ico[6 + i * 16:6 + (i + 1) * 16]
            item = group[6 + i * 14:6 + (i + 1) * 14]
            require(entry[:2] == bytes([pixels % 256] * 2) and item[:2] == entry[:2],
                    f"bad icon dimensions: {exe} {pixels}")
            start = int.from_bytes(entry[12:], "little")
            size = int.from_bytes(entry[8:12], "little")
            require(resource(3, int.from_bytes(item[12:], "little")) == ico[start:start + size],
                    f"stale icon: {exe} {pixels}")
        print(f"icons {exe.name}: all seven sizes match app.ico")
        return ET.fromstring(resource(24, 1).rstrip(b"\x00"))
    finally:
        kernel.FreeLibrary(module)


def check_manifest(exe, elevation, version):
    doc = read_manifest(exe)
    ident = doc.find("{*}assemblyIdentity")
    require(ident is not None and ident.get("version") == f"{version}.0" and
            ident.get("processorArchitecture") == "amd64", f"bad identity: {exe}")
    require(doc.find(".//{*}dpiAwareness").text == "PerMonitorV2", f"bad DPI: {exe}")
    require(doc.find(".//{*}requestedExecutionLevel").get("level") == elevation,
            f"bad elevation: {exe}")
    print(f"manifest {exe.name}: amd64 {version}.0 PerMonitorV2 {elevation}")


def check_sums(text, paths, read):
    entries = [line.split("  ", 1) for line in text.splitlines() if line.strip()]
    require(len(entries) == len(paths) and {name for _, name in entries} == set(paths),
            "missing, extra or duplicate checksum entries")
    for digest, name in entries:
        require(sha256(read(name)).hexdigest() == digest, f"checksum mismatch: {name}")


def main(release, payload):
    import re
    version = re.search(r'^version\s*=\s*"([^\"]+)"', (ROOT / "Cargo.toml").read_text("utf-8"), re.M)[1]
    gui_name = f"drcom4scutGUI-{version}.exe"
    setup_name = f"setup/drcom4scut-Setup-{version}.exe"
    zip_name = f"drcom4scut-Portable-{version}-win-x64.zip"
    gui, setup, uninst = release / gui_name, release / setup_name, payload / "uninstall.exe"
    gui_bytes, setup_bytes, uninst_bytes = (p.read_bytes() for p in (gui, setup, uninst))
    core = (ROOT / "resources" / "drcom4scut.exe").read_bytes()
    require(sha256(core).hexdigest() == CORE_HASH and core in gui_bytes, "embedded core mismatch")
    require(gui_bytes in setup_bytes and uninst_bytes in setup_bytes, "stale Setup payload")
    setup_own = setup_bytes.replace(gui_bytes, b"").replace(uninst_bytes, b"")
    fonts = sorted((ROOT / "resources" / "fonts").glob("*.ttf.zlib"))
    require(len(fonts) == 2, "unexpected font payload files")
    for font in fonts:
        data = font.read_bytes()
        require(data not in gui_bytes and data in setup_own and data in uninst_bytes,
                f"wrong font inclusion: {font.name}")
    check_manifest(gui, "requireAdministrator", version)
    check_manifest(setup, "asInvoker", version)
    check_manifest(uninst, "asInvoker", version)
    with ZipFile(release / zip_name) as archive:
        base = f"drcom4scut-Portable-{version}/"
        names = archive.namelist()
        require(len(names) == 9 and all(n.startswith(base) for n in names), "bad Portable entries")
        require(archive.read(base + "drcom4scutGUI.exe") == gui_bytes, "stale Portable GUI")
        check_sums(archive.read(base + "SHA256SUMS.txt").decode("utf-8"),
                   [n[len(base):] for n in names if n != base + "SHA256SUMS.txt"],
                   lambda n: archive.read(base + n))
    check_sums((release / f"SHA256SUMS-native-{version}.txt").read_text("ascii"),
               [gui_name, setup_name, zip_name], lambda n: (release / n).read_bytes())
    for exe in (gui, setup, uninst, release / zip_name):
        blob = exe.read_bytes()
        label = exe.relative_to(release).as_posix() if exe.is_relative_to(release) else exe.name
        print(f"{len(blob):>9}  {sha256(blob).hexdigest()}  {label}")
    print(f"PASS: core {CORE_HASH}; payloads, fonts, manifests and SHA256SUMS")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(*map(Path, sys.argv[1:]))
