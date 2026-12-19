"""Verify local Release artifacts without executing any of them (Windows, Python 3).

Usage: python scripts/verify-native-release.py RELEASE_DIR PAYLOAD_DIR
"""
import ctypes as c
from ctypes import wintypes as w
from hashlib import sha256
from pathlib import Path
import sys
import re
import struct
import subprocess
from xml.etree import ElementTree as ET
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[1]
CORE_HASH = "21b56c6684ee6bcbf37e41479eaf999ff8d82afc5cc9adb1d5b57e3c2cc39b73"
CORE_LENGTH = 3_134_976


def pe_offsets(blob):
    """Recognize complete PE headers and section data within a byte payload."""
    for match in re.finditer(b"MZ", blob):
        start = match.start()
        if start + 64 > len(blob):
            continue
        pe = start + struct.unpack_from("<I", blob, start + 60)[0]
        if pe < start + 64 or pe + 24 > len(blob) or blob[pe:pe + 4] != b"PE\0\0":
            continue
        machine, sections = struct.unpack_from("<HH", blob, pe + 4)
        opt = struct.unpack_from("<H", blob, pe + 20)[0]
        table = pe + 24 + opt
        if machine not in (0x8664, 0x14c, 0xaa64) or not 0 < sections <= 96 or opt < 96 or table + sections * 40 > len(blob):
            continue
        if all(start + raw + size <= len(blob) for size, raw in
               (struct.unpack_from("<II", blob, table + i * 40 + 16) for i in range(sections))):
            yield start, machine


def check_pe(path, blob, embedded=()):
    offsets = list(pe_offsets(blob))
    require(offsets and offsets[0] == (0, 0x8664), f"not x64 PE: {path}")
    allowed = {0}
    for payload in embedded:
        offset = blob.find(payload)
        require(offset > 0 and blob.find(payload, offset + 1) < 0, f"missing or duplicate Setup payload: {path}")
        allowed.add(offset)
    require({offset for offset, _ in offsets} == allowed, f"unexpected nested PE: {path}")
    for match in re.finditer(b"MZ", blob):
        start = match.start()
        if start + CORE_LENGTH <= len(blob) and blob[start + 0x3c:start + 0x40] and any(p == start for p, _ in offsets):
            require(sha256(blob[start:start + CORE_LENGTH]).hexdigest() != CORE_HASH, f"legacy core: {path}")
    result = subprocess.run(["objdump", "-p", str(path)], capture_output=True, text=True, check=True)
    imports = re.findall(r"DLL Name:\s*(\S+)", result.stdout, re.I)
    require(imports, f"missing imports: {path}")
    forbidden = re.compile(r"^(packet|wpcap|libgcc[^.]*|libstdc\+\+[^.]*|libwinpthread[^.]*|msys[^.]*|cygwin[^.]*)\.dll$", re.I)
    require(not any(forbidden.match(name) for name in imports), f"unexpected runtime import: {path}: {imports}")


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
        res = kernel.FindResourceW(module, 1, 24)  # RT_MANIFEST, resource ID 1
        require(res, f"missing manifest: {exe}")
        size = kernel.SizeofResource(module, res)
        data = kernel.LockResource(kernel.LoadResource(module, res))
        require(size and data, f"unreadable manifest: {exe}")
        return ET.fromstring(c.string_at(data, size).rstrip(b"\x00"))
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
    version = re.search(r'^version\s*=\s*"([^\"]+)"', (ROOT / "Cargo.toml").read_text("utf-8"), re.M)[1]
    gui_name = f"drcom4scutGUI-{version}.exe"
    setup_name = f"setup/drcom4scut-Setup-{version}.exe"
    zip_name = f"drcom4scut-Portable-{version}-win-x64.zip"
    gui, setup, uninst = release / gui_name, release / setup_name, payload / "uninstall.exe"
    gui_bytes, setup_bytes, uninst_bytes = (p.read_bytes() for p in (gui, setup, uninst))
    require((payload / "drcom4scutGUI.exe").read_bytes() == gui_bytes, "stale GUI payload")
    require(not (ROOT / "resources" / "drcom4scut.exe").exists(), "obsolete GUI core resource")
    require(set(p.name for p in payload.iterdir()) == {"drcom4scutGUI.exe", "uninstall.exe"}, "unexpected payload entries")
    check_pe(gui, gui_bytes)
    check_pe(uninst, uninst_bytes)
    check_pe(setup, setup_bytes, (gui_bytes, uninst_bytes))
    license_sources = {
        "licenses/NOTICE.txt": ROOT / "resources/licenses/NOTICE.txt",
        "licenses/GPL-3.0.txt": ROOT / "resources/licenses/GPL-3.0.txt",
        "licenses/lucide-LICENSE": ROOT / "resources/lucide-LICENSE",
        "licenses/font-NOTICE.txt": ROOT / "resources/fonts/NOTICE.txt",
        "licenses/font-OFL.txt": ROOT / "resources/fonts/OFL.txt",
        "licenses/core-LICENSE": ROOT.parent / "drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/LICENSE",
    }
    for name in ("licenses/NOTICE.txt", "licenses/GPL-3.0.txt", "licenses/lucide-LICENSE"):
        require(license_sources[name].read_bytes() in setup_bytes, f"stale Setup license: {name}")
    fonts = sorted((ROOT / "resources" / "fonts").glob("*.ttf.zlib"))
    require(len(fonts) == 2, "unexpected font payload files")
    for font in fonts:
        data = font.read_bytes()
        require(data not in setup_bytes,
                f"wrong font inclusion: {font.name}")
    check_manifest(gui, "requireAdministrator", version)
    check_manifest(setup, "asInvoker", version)
    check_manifest(uninst, "asInvoker", version)
    with ZipFile(release / zip_name) as archive:
        base = f"drcom4scut-Portable-{version}/"
        names = archive.namelist()
        expected = {"drcom4scutGUI.exe", "README.txt", "SHA256SUMS.txt", "licenses/NOTICE.txt",
                    "licenses/GPL-3.0.txt", "licenses/lucide-LICENSE", "licenses/font-NOTICE.txt",
                    "licenses/font-OFL.txt", "licenses/core-LICENSE"}
        require(len(names) == len(expected) and set(names) == {base + n for n in expected}, "bad Portable entries")
        require(archive.read(base + "drcom4scutGUI.exe") == gui_bytes, "stale Portable GUI")
        for name, source in license_sources.items():
            require(archive.read(base + name) == source.read_bytes(), f"stale Portable license: {name}")
        check_sums(archive.read(base + "SHA256SUMS.txt").decode("utf-8"),
                   [n[len(base):] for n in names if n != base + "SHA256SUMS.txt"],
                   lambda n: archive.read(base + n))
    check_sums((release / f"SHA256SUMS-native-{version}.txt").read_text("ascii"),
               [gui_name, setup_name, zip_name], lambda n: (release / n).read_bytes())
    for exe in (gui, setup, uninst, release / zip_name):
        blob = exe.read_bytes()
        label = exe.relative_to(release).as_posix() if exe.is_relative_to(release) else exe.name
        print(f"{len(blob):>9}  {sha256(blob).hexdigest()}  {label}")
    print("PASS: single-process PE payloads, imports, fonts, manifests and SHA256SUMS")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(*map(Path, sys.argv[1:]))
