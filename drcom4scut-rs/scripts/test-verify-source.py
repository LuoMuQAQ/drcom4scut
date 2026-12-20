"""Exercise revision archive validation without committing or updating the working tree."""
from pathlib import Path
import subprocess
import sys
import tempfile
from zipfile import ZipFile

revision, scratch = sys.argv[1:]
prefix = "TideLink-Source-baseline/"
verifier = Path(__file__).with_name("verify-native-release.py").resolve()
repo = verifier.parents[2]


def check(archive, failure=None):
    result = subprocess.run([sys.executable, str(verifier), "--source", revision, str(archive), prefix], capture_output=True, text=True)
    if failure is None:
        if result.returncode != 0:
            raise SystemExit(result.stderr)
        print(result.stdout.strip())
    elif result.returncode == 0 or failure not in result.stderr:
        raise SystemExit(f"wrong result {result.returncode}: {result.stdout}\n{result.stderr}")
    else:
        print(f"PASS source negative: {failure}")


with tempfile.TemporaryDirectory(prefix="source-archive-", dir=scratch) as temp:
    root = Path(temp)
    original = root / "baseline.zip"
    subprocess.run(["git", "-C", str(repo), "-c", "core.autocrlf=false", "-c", "core.eol=lf", "archive", "--format=zip", f"--prefix={prefix}", f"--output={original}", revision], check=True)
    check(original)
    with ZipFile(original) as archive:
        files = [(entry.filename, archive.read(entry)) for entry in archive.infolist() if not entry.is_dir()]
    for name, entries, failure in [
        ("extra", files + [(prefix + "local-only.txt", b"test")], "missing or extra source entries"),
        ("duplicate", files + [files[0]], "duplicate source entries"),
        ("missing", files[1:], "missing or extra source entries"),
        ("traversal", files + [(prefix + "../outside", b"test")], "missing or extra source entries"),
        ("changed", [(files[0][0], b"changed")] + files[1:], "source content mismatch"),
    ]:
        path = root / f"{name}.zip"
        with ZipFile(path, "w") as archive:
            for entry, data in entries:
                archive.writestr(entry, data)
        check(path, failure)
