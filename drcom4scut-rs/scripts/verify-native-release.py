"""Verify local Release artifacts without executing any of them (Windows, Python 3).

Usage: python scripts/verify-native-release.py RELEASE_DIR PAYLOAD_DIR
"""
import ctypes as c
import io
import tomllib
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
PRODUCT = (ROOT / "resources/product-name.txt").read_text("utf-8").strip()
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["package"]["version"]
GUI_NAME = f"{PRODUCT}-{VERSION}.exe"
SETUP_NAME = f"setup/{PRODUCT}-Setup-{VERSION}.exe"
ZIP_NAME = f"{PRODUCT}-Portable-{VERSION}-win-x64.zip"
SUMS_NAME = f"SHA256SUMS-native-{VERSION}.txt"
ICON_SIZES = {16, 20, 24, 32, 40, 48, 64, 96, 128, 256}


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


def pe_imports(blob):
    """Parse PE32+ import and delay-import DLL names directly without external tools."""
    pe = struct.unpack_from("<I", blob, 60)[0]
    require(pe + 24 <= len(blob) and blob[pe:pe + 4] == b"PE\0\0", "invalid PE header")
    sections = struct.unpack_from("<H", blob, pe + 6)[0]
    opt_size = struct.unpack_from("<H", blob, pe + 20)[0]
    opt = pe + 24
    require(opt + opt_size <= len(blob) and opt_size >= 112, "truncated PE optional header")
    require(struct.unpack_from("<H", blob, opt)[0] == 0x20b, "not PE32+ optional header")
    num_dirs = struct.unpack_from("<I", blob, opt + 108)[0]
    table = opt + opt_size
    sec_list = []
    for i in range(sections):
        vsize, vaddr, raw_size, raw_ptr = struct.unpack_from("<IIII", blob, table + i * 40 + 8)
        sec_list.append((vaddr, max(vsize, raw_size), raw_size, raw_ptr))

    def rva_to_off(rva):
        for vaddr, span, raw_size, raw_ptr in sec_list:
            if vaddr <= rva < vaddr + span and rva - vaddr < raw_size:
                off = raw_ptr + (rva - vaddr)
                if off < len(blob):
                    return off
        return None

    def read_cstr(rva):
        off = rva_to_off(rva)
        if off is None:
            return None
        end = blob.find(b"\0", off)
        require(end > off, "unterminated import DLL name")
        return blob[off:end].decode("ascii", errors="strict")

    imports = []
    if num_dirs > 1 and opt_size >= 128:
        imp_rva, imp_size = struct.unpack_from("<II", blob, opt + 120)
        if imp_rva and imp_size:
            off = rva_to_off(imp_rva)
            require(off is not None, "invalid import table RVA")
            while off + 20 <= len(blob):
                desc = struct.unpack_from("<5I", blob, off)
                if desc == (0, 0, 0, 0, 0):
                    break
                name = read_cstr(desc[3])
                require(name is not None, "invalid import DLL name RVA")
                imports.append(name)
                off += 20
    if num_dirs > 13 and opt_size >= 224:
        dimp_rva, dimp_size = struct.unpack_from("<II", blob, opt + 216)
        if dimp_rva and dimp_size:
            off = rva_to_off(dimp_rva)
            require(off is not None, "invalid delay-import table RVA")
            while off + 32 <= len(blob):
                desc = struct.unpack_from("<8I", blob, off)
                if all(v == 0 for v in desc):
                    break
                if desc[1]:
                    name = read_cstr(desc[1])
                    require(name is not None, "invalid delay-import DLL name RVA")
                    imports.append(name)
                off += 32
    return imports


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
    imports = pe_imports(blob)
    require(imports, f"missing imports: {path}")
    forbidden = re.compile(
        r"^(packet|wpcap|vcruntime[^.]*|msvcp[^.]*|msvcr[^.]*|ucrtbase|api-ms-win-crt-[^.]*|libgcc[^.]*|libstdc\+\+[^.]*|libwinpthread[^.]*|msys[^.]*|cygwin[^.]*)\.dll$",
        re.I,
    )
    require(not any(forbidden.match(name) for name in imports), f"unexpected runtime import: {path}: {imports}")


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def read_resource(exe, resource_type, resource_id):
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
        res = kernel.FindResourceW(module, resource_id, resource_type)
        require(res, f"missing resource {resource_type}/{resource_id}: {exe}")
        size = kernel.SizeofResource(module, res)
        data = kernel.LockResource(kernel.LoadResource(module, res))
        require(size and data, f"unreadable resource {resource_type}/{resource_id}: {exe}")
        return c.string_at(data, size)
    finally:
        kernel.FreeLibrary(module)


def check_manifest(exe, elevation, version):
    doc = ET.fromstring(read_resource(exe, 24, 1).rstrip(b"\x00"))
    ident = doc.find("{*}assemblyIdentity")
    require(ident is not None and ident.get("version") == f"{version}.0" and
            ident.get("processorArchitecture") == "amd64", f"bad identity: {exe}")
    require(doc.find(".//{*}dpiAwareness").text == "PerMonitorV2", f"bad DPI: {exe}")
    require(doc.find(".//{*}requestedExecutionLevel").get("level") == elevation,
            f"bad elevation: {exe}")
    require(doc.find("{*}description").text == PRODUCT, f"bad manifest brand: {exe}")
    print(f"manifest {exe.name}: amd64 {version}.0 PerMonitorV2 {elevation}")


def ico_frames(blob):
    from PIL import Image
    reserved, kind, count = struct.unpack_from("<HHH", blob)
    require((reserved, kind, count) == (0, 1, len(ICON_SIZES)), "bad approved ICO directory")
    frames = {}
    for i in range(count):
        entry = blob[6 + i * 16: 22 + i * 16]
        width, height, _, _, planes, bits, length, offset = struct.unpack("<BBBBHHII", entry)
        size = width or 256
        require((height or 256) == size and size not in frames and size in ICON_SIZES,
                "bad or duplicate ICO size")
        require(offset >= 6 + count * 16 and offset + length <= len(blob), "bad ICO frame extent")
        data = blob[offset:offset + length]
        # Rewrap one frame to decode PNG or DIB using the same ICO decoder.
        single = struct.pack("<HHH", 0, 1, 1) + entry[:12] + struct.pack("<I", 22) + data
        with Image.open(io.BytesIO(single)) as image:
            rgba = image.convert("RGBA")
            require(rgba.size == (size, size) and rgba.getchannel("A").getextrema() == (0, 255),
                    f"invalid ICO pixels/alpha: {size}")
        frames[size] = (entry[:12], data)
    require(set(frames) == ICON_SIZES, "missing ICO sizes")
    return frames


def check_icons(exe):
    approved = ico_frames((ROOT / "resources/app.ico").read_bytes())
    group = read_resource(exe, 14, 1)
    require(struct.unpack_from("<HHH", group) == (0, 1, len(approved)) and
            len(group) == 6 + 14 * len(approved), f"bad PE icon group: {exe}")
    seen = set()
    for i in range(len(approved)):
        entry = group[6 + i * 14:20 + i * 14]
        size = entry[0] or 256
        require(size in approved and size not in seen, f"bad PE icon size: {exe}")
        seen.add(size)
        metadata, expected = approved[size]
        require(entry[:12] == metadata, f"bad PE icon metadata: {exe} {size}")
        identifier = struct.unpack_from("<H", entry, 12)[0]
        require(read_resource(exe, 3, identifier) == expected, f"stale PE icon frame: {exe} {size}")
    print(f"icon {exe.name}: {len(seen)} approved frames")


def version_blocks(blob, start=0, end=None):
    """Decode aligned VS_VERSIONINFO blocks (value length is in words for text)."""
    end = len(blob) if end is None else end
    while start + 6 <= end:
        length, value_length, kind = struct.unpack_from("<HHH", blob, start)
        require(length >= 6 and start + length <= end, "invalid VERSIONINFO block")
        limit = start + length
        cursor = start + 6
        while cursor + 2 <= limit and blob[cursor:cursor + 2] != b"\0\0":
            cursor += 2
        require(cursor + 2 <= limit, "invalid VERSIONINFO key")
        key = blob[start + 6:cursor].decode("utf-16-le")
        cursor = (cursor + 2 + 3) & ~3
        value_end = cursor + value_length * (2 if kind == 1 else 1)
        require(value_end <= limit, "invalid VERSIONINFO value")
        value = blob[cursor:value_end]
        yield key, value
        yield from version_blocks(blob, (value_end + 3) & ~3, limit)
        start = (limit + 3) & ~3


def check_version(exe, description):
    values = dict(version_blocks(read_resource(exe, 16, 1)))
    quad = f"{VERSION}.0"
    major, minor, patch, build = map(int, quad.split("."))
    fixed = struct.unpack_from("<6I", values["VS_VERSION_INFO"])
    require(fixed[0] == 0xFEEF04BD and fixed[2:6] == ((major << 16) | minor, (patch << 16) | build) * 2,
            f"bad fixed version: {exe}")
    for key, expected in {"ProductName": PRODUCT, "FileDescription": description,
                          "FileVersion": quad, "ProductVersion": quad}.items():
        require(values.get(key, b"").decode("utf-16-le").rstrip("\0") == expected,
                f"bad VERSIONINFO {key}: {exe}")


def check_sums(text, paths, read):
    entries = [line.split("  ", 1) for line in text.splitlines() if line.strip()]
    require(len(entries) == len(paths) and {name for _, name in entries} == set(paths),
            "missing, extra or duplicate checksum entries")
    for digest, name in entries:
        require(sha256(read(name)).hexdigest() == digest, f"checksum mismatch: {name}")


def main(release, payload):
    version, gui_name, setup_name, zip_name = VERSION, GUI_NAME, SETUP_NAME, ZIP_NAME
    expected_release = {gui_name, setup_name, zip_name, SUMS_NAME}
    require({p.relative_to(release).as_posix() for p in release.rglob("*") if p.is_file()} == expected_release,
            "unexpected or missing release entries")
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
    for exe, description in [(gui, PRODUCT), (setup, f"{PRODUCT} Setup"), (uninst, f"{PRODUCT} Uninstaller")]:
        check_icons(exe)
        check_version(exe, description)
    with ZipFile(release / zip_name) as archive:
        base = f"{PRODUCT}-Portable-{version}/"
        names = archive.namelist()
        expected = {"drcom4scutGUI.exe", "README.txt", "SHA256SUMS.txt", "licenses/NOTICE.txt",
                    "licenses/GPL-3.0.txt", "licenses/lucide-LICENSE", "licenses/font-NOTICE.txt",
                    "licenses/font-OFL.txt", "licenses/core-LICENSE"}
        require(len(names) == len(expected) and set(names) == {base + n for n in expected}, "bad Portable entries")
        require(archive.read(base + "drcom4scutGUI.exe") == gui_bytes, "stale Portable GUI")
        readme = (ROOT / "resources/portable-README.txt").read_bytes().decode("utf-8").replace("@VERSION@", version)
        require(archive.read(base + "README.txt") == readme.encode("utf-8-sig"), "stale Portable README")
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


def verify_source(revision, archive, prefix):
    repo = ROOT.parent
    require(prefix and prefix.endswith("/") and ".." not in prefix.split("/") and not prefix.startswith("/") and "\\" not in prefix,
            "invalid source prefix")
    git = ["git", "-C", str(repo), "-c", "core.autocrlf=false", "-c", "core.eol=lf"]
    commit = subprocess.check_output(git + ["rev-parse", "--verify", revision + "^{commit}"]).strip().decode("ascii")
    tree = subprocess.check_output(git + ["ls-tree", "-r", "-z", commit])
    expected = {}
    for item in tree.split(b"\0"):
        if not item:
            continue
        meta, path = item.split(b"\t", 1)
        mode, kind, digest = meta.split()
        require(kind == b"blob" and mode in (b"100644", b"100755"), "unsupported source tree object")
        expected[prefix + path.decode("utf-8")] = digest.decode("ascii")
    with ZipFile(archive) as zipped:
        entries = zipped.infolist()
        names = [entry.filename for entry in entries]
        require(len(set(names)) == len(names), "duplicate source entries")
        files = {entry.filename for entry in entries if not entry.is_dir()}
        require(files == set(expected), "missing or extra source entries")
        directories = {prefix} | {name[:i + 1] for name in files for i, ch in enumerate(name) if ch == "/"}
        require(all(not entry.is_dir() or entry.filename in directories for entry in entries), "unexpected source directory")
        for name, digest in expected.items():
            require(zipped.read(name) == subprocess.check_output(git + ["cat-file", "blob", digest]), f"source content mismatch: {name}")
    print(f"PASS source {commit}: {len(expected)} Git blobs")


if __name__ == "__main__":
    if len(sys.argv) == 5 and sys.argv[1] == "--source":
        verify_source(sys.argv[2], Path(sys.argv[3]), sys.argv[4])
    elif len(sys.argv) != 3:
        sys.exit(__doc__)
    else:
        main(*map(Path, sys.argv[1:]))
