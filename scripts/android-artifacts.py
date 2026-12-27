"""Fetch the pinned Android artifacts and lay them out for T1 and T2.

Reads `scripts/android-image.lock`, which records the URL, size and digests of
each artifact. Nothing here consults a live index: the lock is the input and a
mismatch is a failure, not a reason to download something newer.

    python3 scripts/android-artifacts.py fetch <workdir>

writes:

    <workdir>/cache/arm64-v8a-24_r09.zip      the system image zip
    <workdir>/cache/com.termux_1022.apk       the Termux APK
    <workdir>/root/lib64/*.so                 the image's own /system/lib64
    <workdir>/root/bin/linker64               the image's own dynamic linker
    <workdir>/root/system -> .                so `-L <workdir>/root` resolves /system
    <workdir>/apk/libtermux.so                the APK's arm64-v8a library

and prints what it found, including the symbol-type census of the image's
`libc.so`: the number of defined FUNC and IFUNC entries. T1's job prints that
census in its own output so a green run is not read as evidence about IFUNCs it
never saw.
"""

from __future__ import annotations

import hashlib
import struct
import subprocess
import sys
import urllib.request
from pathlib import Path

LOCK = Path(__file__).resolve().parent / "android-image.lock"


def read_lock() -> list[dict[str, str]]:
    rows: list[dict[str, str]] = []
    header: list[str] = []
    for line in LOCK.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        # The column names live on a comment line, the way scripts/corpus.lock
        # records them; the rows below it are tab-separated data.
        if line.startswith("# package"):
            header = line.lstrip("# ").split("\t")
            continue
        if line.lstrip().startswith("#"):
            continue
        fields = line.split("\t")
        if not header:
            raise SystemExit("scripts/android-image.lock has no '# package' column line")
        rows.append(dict(zip(header, fields)))
    return rows


def digest(path: Path, algorithm: str) -> str:
    hasher = hashlib.new(algorithm)
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            hasher.update(chunk)
    return hasher.hexdigest()


def fetch(row: dict[str, str], cache: Path) -> Path:
    target = cache / row["filename"]
    size = int(row["size"])
    if target.exists() and target.stat().st_size == size:
        print(f"{row['package']}: reusing {target} ({size} bytes)")
    else:
        print(f"{row['package']}: downloading {row['url']}")
        with urllib.request.urlopen(row["url"]) as response, target.open("wb") as handle:
            while chunk := response.read(1 << 20):
                handle.write(chunk)
    if target.stat().st_size != size:
        raise SystemExit(
            f"{row['package']}: size {target.stat().st_size} is not the pinned {size}"
        )
    actual = digest(target, "sha256")
    if actual != row["sha256"]:
        raise SystemExit(f"{row['package']}: sha256 {actual} is not the pinned {row['sha256']}")
    if row.get("sha1", "-") != "-":
        published = digest(target, "sha1")
        if published != row["sha1"]:
            raise SystemExit(
                f"{row['package']}: sha1 {published} is not the publisher's {row['sha1']}"
            )
        print(f"{row['package']}: sha1 matches the publisher's {published}")
    print(f"{row['package']}: sha256 {actual}")
    return target


def seven_zip(archive: Path, destination: Path, members: list[str]) -> None:
    destination.mkdir(parents=True, exist_ok=True)
    command = ["7z", "x", "-y", f"-o{destination}", str(archive), *members]
    result = subprocess.run(command, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        raise SystemExit(f"7z failed on {archive}: {result.stdout}{result.stderr}")


def symbol_census(library: Path) -> tuple[int, int]:
    """(defined FUNC, defined IFUNC) in an ELF64 AArch64 object's .dynsym."""
    image = library.read_bytes()
    section_offset = struct.unpack_from("<Q", image, 0x28)[0]
    entry_size = struct.unpack_from("<H", image, 0x3A)[0]
    count = struct.unpack_from("<H", image, 0x3C)[0]
    sections = []
    for index in range(count):
        base = section_offset + index * entry_size
        name, kind, _flags, _addr, offset, size, link, _info, _align, _entsize = (
            struct.unpack_from("<IIQQQQIIQQ", image, base)
        )
        sections.append({"kind": kind, "offset": offset, "size": size, "link": link})
    dynamic = next(section for section in sections if section["kind"] == 11)
    functions = 0
    ifuncs = 0
    for offset in range(dynamic["offset"], dynamic["offset"] + dynamic["size"], 24):
        _name, info, _other, section_index, _value, _size = struct.unpack_from(
            "<IBBHQQ", image, offset
        )
        if section_index == 0:
            continue
        kind = info & 0xF
        if kind == 2:
            functions += 1
        elif kind == 10:
            ifuncs += 1
    return functions, ifuncs


def main(argv: list[str]) -> int:
    if len(argv) != 3 or argv[1] != "fetch":
        print(__doc__)
        return 2
    workdir = Path(argv[2])
    cache = workdir / "cache"
    cache.mkdir(parents=True, exist_ok=True)
    rows = {row["package"]: row for row in read_lock()}
    image_zip = fetch(rows["system-image-android-24-default-arm64-v8a"], cache)
    apk = fetch(rows["termux-apk"], cache)

    seven_zip(image_zip, workdir / "image", ["arm64-v8a/system.img"])
    system_image = workdir / "image" / "arm64-v8a" / "system.img"
    root = workdir / "root"
    seven_zip(system_image, root, ["lib64/*.so", "bin/linker64"])
    link = root / "system"
    if not link.exists():
        link.symlink_to(".", target_is_directory=True)
    seven_zip(apk, workdir / "apk", ["lib/arm64-v8a/libtermux.so"])

    libc = root / "lib64" / "libc.so"
    functions, ifuncs = symbol_census(libc)
    print(f"libc.so: {libc} ({libc.stat().st_size} bytes)")
    print(f"libc.so symbols: {functions} defined FUNC, {ifuncs} defined IFUNC")
    if functions == 0:
        raise SystemExit("the image's libc.so defines no functions; the artifacts are wrong")
    termux = workdir / "apk" / "lib" / "arm64-v8a" / "libtermux.so"
    print(f"libtermux.so: {termux} ({termux.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
