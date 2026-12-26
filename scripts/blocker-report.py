#!/usr/bin/env python3
"""Build the corpus for the blocker report and run it.

The report itself is `crates/proxy-bridge/examples/real_coverage.rs`. This script
only prepares its input, because the runtime loader cannot: after the M1 work the
loader applies every relocation or refuses the image, and most real libraries
carry `TLS_TPREL64` relocations. So the function bytes are read from the image
file instead, by symbol address, and the translator stays the only judge of what
lowers.

What it does for each library:

1. takes the exact version and SHA-256 from the Debian `trixie` arm64 package
   index, so the corpus is pinned rather than "whatever is on the mirror today";
2. downloads the `.deb`, verifies its size and SHA-256, and extracts it;
3. lists its defined function symbols with `readelf -sW` and writes a manifest
   of (name, address, offset, size) for the example.

Binaries are never committed: they are downloaded into a cache directory.

Usage:

    scripts/blocker-report.py                       # the five-library corpus
    scripts/blocker-report.py --library libc6       # one library
    scripts/blocker-report.py --check               # the example's self test
    scripts/blocker-report.py --image lib.so --names names.txt --label libc.so.6

The `--image/--names` form reproduces the historical measurement: a shared
object already on disk plus a list of function names, one per line, exactly as
`docs/COVERAGE.md` describes it.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import subprocess
import sys
import urllib.request
from pathlib import Path

MIRROR = "https://deb.debian.org/debian"
INDEX = f"{MIRROR}/dists/trixie/main/binary-arm64/Packages.xz"
CORPUS = ["libc6", "zlib1g", "libsqlite3-0", "libssl3t64", "libstdc++6"]
CACHE = Path("/tmp/barzek-blocker-corpus")
EXAMPLE = "real_coverage"


def run(command: list[str], **kwargs) -> subprocess.CompletedProcess:
    result = subprocess.run(command, capture_output=True, text=True, **kwargs)
    if result.returncode != 0:
        sys.stderr.write(" ".join(command) + "\n" + result.stderr)
        raise SystemExit(f"command failed with status {result.returncode}")
    return result


def fetch(url: str, destination: Path) -> Path:
    if destination.exists():
        return destination
    destination.parent.mkdir(parents=True, exist_ok=True)
    with urllib.request.urlopen(url) as response, open(destination, "wb") as handle:
        shutil.copyfileobj(response, handle)
    return destination


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def package_index(cache: Path) -> dict[str, dict[str, str]]:
    """Parse the Debian index into name -> version/size/sha256/filename."""
    archive = fetch(INDEX, cache / "Packages.xz")
    text = subprocess.run(
        ["xz", "-dc", str(archive)], capture_output=True, text=True, check=True
    ).stdout
    wanted = set(CORPUS)
    index: dict[str, dict[str, str]] = {}
    for block in text.split("\n\n"):
        fields: dict[str, str] = {}
        for line in block.splitlines():
            if line[:1] in (" ", "\t") or ":" not in line:
                continue
            key, _, value = line.partition(":")
            fields[key.strip()] = value.strip()
        name = fields.get("Package")
        if name in wanted:
            index[name] = fields
    missing = wanted - set(index)
    if missing:
        raise SystemExit(f"packages missing from the index: {sorted(missing)}")
    return index


def extract(package: str, fields: dict[str, str], cache: Path) -> Path:
    """Download, verify and extract one package. Returns the extraction root."""
    deb = cache / "debs" / Path(fields["Filename"]).name
    fetch(f"{MIRROR}/{fields['Filename']}", deb)
    expected_size = int(fields["Size"])
    if deb.stat().st_size != expected_size:
        raise SystemExit(
            f"{package}: size mismatch, expected {expected_size}, got {deb.stat().st_size}"
        )
    digest = sha256(deb)
    if digest != fields["SHA256"]:
        raise SystemExit(f"{package}: SHA-256 mismatch, expected {fields['SHA256']}, got {digest}")
    root = cache / "root" / package
    if not root.exists():
        root.mkdir(parents=True, exist_ok=True)
        run(["dpkg-deb", "-x", str(deb), str(root)])
    return root


def find_library(root: Path, package: str) -> Path:
    """Pick the shared object the package is named after."""
    expected = {
        "libc6": "libc.so.6",
        "zlib1g": "libz.so.1",
        "libsqlite3-0": "libsqlite3.so.0",
        "libssl3t64": "libssl.so.3",
        "libstdc++6": "libstdc++.so.6",
    }[package]
    candidates = sorted(root.rglob(f"{expected}*"))
    real = [path for path in candidates if not path.is_symlink()]
    if not real:
        raise SystemExit(f"{package}: no {expected} under {root}")
    # Prefer the file the versioned name points at: the largest real file.
    return max(real, key=lambda path: path.stat().st_size)


def function_symbols(library: Path) -> list[tuple[str, int, int]]:
    """Defined function symbols with a size, deduplicated by name.

    `readelf -sW` on a stripped library shows the dynamic symbol table, which is
    the exported surface; that is the honest measurement for a shipped `.so`.
    """
    output = run(["readelf", "-sW", str(library)]).stdout
    found: dict[str, tuple[int, int]] = {}
    for line in output.splitlines():
        parts = line.split()
        if len(parts) < 8 or not parts[0].endswith(":"):
            continue
        try:
            value = int(parts[1], 16)
            size = int(parts[2], 10)
        except ValueError:
            continue
        kind, _, _, index = parts[3], parts[4], parts[5], parts[6]
        name = parts[7].split("@")[0]
        if kind != "FUNC" or index in ("UND", "ABS") or size == 0 or not name:
            continue
        found.setdefault(name, (value, size))
    return sorted((name, value, size) for name, (value, size) in found.items())


def write_manifest(
    path: Path,
    library: Path,
    label: str,
    package: str,
    digest: str,
    symbols: list[tuple[str, int, int]],
) -> Path:
    lines = [
        "# barzek-blocker-manifest 1",
        f"library\t{label}",
        f"package\t{package}",
        f"deb_sha256\t{digest}",
        f"image\t{library}",
    ]
    for name, value, size in symbols:
        # offset equals the symbol's virtual address: the loader's own
        # `code_for` indexes the image file by address, and reproducing that is
        # what keeps these numbers comparable with the earlier measurement.
        lines.append(f"function\t{name}\t0x{value:x}\t0x{value:x}\t{size}")
    path.write_text("\n".join(lines) + "\n")
    return path


def example_binary() -> Path:
    """Build the example once and return the binary, so the corpus run is one build."""
    run(["cargo", "build", "--release", "--quiet", "-p", "proxy-bridge", "--example", EXAMPLE])
    metadata = json.loads(
        run(["cargo", "metadata", "--format-version", "1", "--no-deps"]).stdout
    )
    return Path(metadata["target_directory"]) / "release" / "examples" / EXAMPLE


def corpus_manifests(
    index: dict[str, dict[str, str]], only: list[str], cache: Path
) -> list[Path]:
    manifests = []
    for package in only:
        fields = index[package]
        root = extract(package, fields, cache)
        library = find_library(root, package)
        symbols = function_symbols(library)
        label = library.name
        manifest = write_manifest(
            cache / f"{package}.manifest",
            library,
            label,
            f"{package} {fields['Version']}",
            fields["SHA256"],
            symbols,
        )
        print(
            f"{package} {fields['Version']}: {len(symbols)} exported functions in {library.name}",
            file=sys.stderr,
        )
        manifests.append(manifest)
    return manifests


def historical_manifest(image: Path, names: Path, label: str, cache: Path) -> Path:
    symbols = names.read_text().split()
    values = {name: (0, 0) for name in symbols}
    output = run(["readelf", "-sW", str(image)]).stdout
    for line in output.splitlines():
        parts = line.split()
        if len(parts) < 8 or not parts[0].endswith(":"):
            continue
        name = parts[7].split("@")[0]
        if name not in values:
            continue
        try:
            value = int(parts[1], 16)
            size = int(parts[2], 10)
        except ValueError:
            continue
        if values[name] == (0, 0) and size > 0:
            values[name] = (value, size)
    rows = [(name, *values[name]) for name in symbols if values[name] != (0, 0)]
    return write_manifest(
        cache / "historical.manifest",
        image,
        label,
        "supplied image",
        sha256(image),
        rows,
    )


def print_table(report: dict) -> None:
    print()
    header = f"{'library':<22}{'lowered':>9}{'total':>8}{'percent':>9}  package"
    print(header)
    print("-" * len(header))
    for library in report["libraries"]:
        print(
            f"{library['name']:<22}{library['lowered']:>9}{library['functions']:>8}"
            f"{library['percent']:>8.1f}%  {library['package']}"
        )
    total = report["total"]
    print("-" * len(header))
    print(
        f"{'total':<22}{total['lowered']:>9}{total['functions']:>8}"
        f"{total['percent']:>8.1f}%"
    )
    print()
    print("corpus pinned by SHA-256 (Debian trixie, arm64):")
    for library in report["libraries"]:
        print(f"  {library['name']:<20} {library['deb_sha256']}  {library['package']}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--library", action="append", choices=CORPUS)
    parser.add_argument("--image")
    parser.add_argument("--names")
    parser.add_argument("--label", default="supplied.so")
    parser.add_argument("--cache", default=str(CACHE))
    parser.add_argument("--json-out", default=str(CACHE / "blocker-report.json"))
    parser.add_argument("--top", default="10")
    parser.add_argument("--check", action="store_true", help="run the example's self test")
    arguments = parser.parse_args()

    cache = Path(arguments.cache)
    cache.mkdir(parents=True, exist_ok=True)

    if arguments.check:
        run([str(example_binary()), "--self-test"])
        print("self test passed", file=sys.stderr)
        return 0

    if arguments.image:
        if not arguments.names:
            parser.error("--image needs --names")
        manifests = [
            historical_manifest(
                Path(arguments.image), Path(arguments.names), arguments.label, cache
            )
        ]
    else:
        index = package_index(cache)
        manifests = corpus_manifests(index, arguments.library or CORPUS, cache)

    command = [str(example_binary())]
    for manifest in manifests:
        command += ["--manifest", str(manifest)]
    command += ["--json-out", arguments.json_out, "--top", str(arguments.top)]
    print(run(command).stdout)
    report = json.loads(Path(arguments.json_out).read_text())
    print_table(report)
    print(f"json: {arguments.json_out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
