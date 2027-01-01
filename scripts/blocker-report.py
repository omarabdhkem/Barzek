#!/usr/bin/env python3
"""Build the corpus for the blocker report and run it.

The report itself is `crates/proxy-bridge/examples/real_coverage.rs`. This script
only prepares its input, because the runtime loader cannot: after the M1 work the
loader applies every relocation or refuses the image, and most real libraries
carry `TLS_TPREL64` relocations. So the function bytes are read from the image
file instead, by symbol address, and the translator stays the only judge of what
lowers.

What it does for each library:

1. reads the exact version, size and SHA-256 from `scripts/corpus.lock`, which is
   in the repository, so the corpus is pinned rather than "whatever is on the
   mirror today"; the live index is only consulted by `--update-lock`;
2. downloads the `.deb`, verifies its size and SHA-256, and extracts it, writing
   a marker in the extraction root so a root left by an interrupted extraction is
   an error rather than a smaller corpus;
3. lists its defined function symbols with `readelf -sW` and writes a manifest
   of (name, address, offset, size) for the example.

Binaries are never committed: they are downloaded into a cache directory.

Usage:

    scripts/blocker-report.py                       # the five-library corpus
    scripts/blocker-report.py --library libc6       # one library
    scripts/blocker-report.py --check               # the example's self test
    scripts/blocker-report.py --image lib.so --names names.txt --label libc.so.6

The `--image/--names` form reproduces the historical single-library measurement:
a shared object already on disk plus a list of function names, one per line,
exactly as the earlier version of `docs/COVERAGE.md` described it. That path is
**outside the pinned corpus**: nothing it prints is verified against
`scripts/corpus.lock`, and its digest line names the file you supplied, so a
total from it is not comparable with the corpus table.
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
EXPECTED_LIBRARY = {
    "libc6": "libc.so.6",
    "zlib1g": "libz.so.1",
    "libsqlite3-0": "libsqlite3.so.0",
    "libssl3t64": "libssl.so.3",
    "libstdc++6": "libstdc++.so.6",
}
LOCK = Path(__file__).resolve().parent / "corpus.lock"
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


def load_lock(path: Path) -> dict[str, dict[str, str]]:
    """Read scripts/corpus.lock into package -> fields.

    The lock is the only source of versions and digests for a measurement. A
    package missing from it is an error, not a reason to ask the mirror what is
    current: that is how a number stops being reproducible.
    """
    entries: dict[str, dict[str, str]] = {}
    for line in path.read_text().splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        fields = line.split("\t")
        if len(fields) != 6:
            raise SystemExit(f"{path}: malformed line: {line}")
        package, version, filename, size, digest, library = fields
        entries[package] = {
            "Package": package,
            "Version": version,
            "Filename": filename,
            "Size": size,
            "SHA256": digest,
            "Library": library,
        }
    missing = set(CORPUS) - set(entries)
    if missing:
        raise SystemExit(f"packages missing from {path}: {sorted(missing)}")
    return entries


def load_corpus_lock(
    path: Path,
) -> tuple[list[str], dict[str, list[dict[str, str]]], dict[str, str]]:
    """Read a pre-registered corpus lock: one block per distribution, never pooled.

    The rows are distribution, package, version, filename, size, sha256, soname,
    lib_bytes. The mirrors come from the `# index <distribution>: <url>` header
    lines, so the archive each row is fetched from is the one recorded when the
    list was closed.
    """
    mirrors: dict[str, str] = {}
    rows: dict[str, list[dict[str, str]]] = {}
    order: list[str] = []
    for line in path.read_text().splitlines():
        if line.startswith("#"):
            if line.startswith("# index "):
                name, _, rest = line[len("# index "):].partition(": ")
                url = rest.split(" sha256=")[0]
                if "/dists/" not in url:
                    raise SystemExit(
                        f"{path}: index URL for {name.strip()!r} has no /dists/ segment, "
                        f"so the archive root cannot be derived: {url}"
                    )
                mirrors.setdefault(name.strip(), url.split("/dists/")[0])
            continue
        if not line.strip():
            continue
        fields = line.split("\t")
        if len(fields) != 8:
            raise SystemExit(f"{path}: malformed line: {line}")
        distribution, package, version, filename, size, digest, soname, lib_bytes = fields
        if distribution not in rows:
            rows[distribution] = []
            order.append(distribution)
        rows[distribution].append(
            {
                "Distribution": distribution,
                "Package": package,
                "Version": version,
                "Filename": filename,
                "Size": size,
                "SHA256": digest,
                "Library": soname,
                "LibraryBytes": lib_bytes,
            }
        )
    for distribution in order:
        if distribution not in mirrors:
            raise SystemExit(
                f"{path}: block {distribution!r} has rows but no `# index {distribution}:` "
                f"header line, so the archive it was pinned from is unknown"
            )
    return order, rows, mirrors


def update_lock(path: Path) -> None:
    """Rewrite the lock from the live index. The only thing that may change it."""
    archive = fetch(INDEX, CACHE / "Packages.xz")
    if archive.exists():
        archive.unlink()
    archive = fetch(INDEX, CACHE / "Packages.xz")
    text = subprocess.run(
        ["xz", "-dc", str(archive)], capture_output=True, text=True, check=True
    ).stdout
    wanted = set(CORPUS)
    found: dict[str, dict[str, str]] = {}
    for block in text.split("\n\n"):
        fields: dict[str, str] = {}
        for line in block.splitlines():
            if line[:1] in (" ", "\t") or ":" not in line:
                continue
            key, _, value = line.partition(":")
            fields[key.strip()] = value.strip()
        name = fields.get("Package")
        if name in wanted:
            found[name] = fields
    missing = wanted - set(found)
    if missing:
        raise SystemExit(f"packages missing from the index: {sorted(missing)}")
    lines = [
        "# Barzek coverage corpus, pinned.",
        "#",
        "# Read by scripts/blocker-report.py. Every download is verified against the size",
        "# and SHA-256 here before it is extracted; the live Debian index is not consulted",
        "# for a measurement.",
        "#",
        "# package\tversion\tfilename\tsize\tsha256\tlibrary",
    ]
    for package in CORPUS:
        fields = found[package]
        lines.append(
            "\t".join(
                [
                    package,
                    fields["Version"],
                    fields["Filename"],
                    fields["Size"],
                    fields["SHA256"],
                    EXPECTED_LIBRARY[package],
                ]
            )
        )
    path.write_text("\n".join(lines) + "\n")
    print(f"rewrote {path} from the live index", file=sys.stderr)


def extract(
    package: str, fields: dict[str, str], cache: Path, mirror: str = MIRROR
) -> Path:
    """Download, verify and extract one package. Returns the extraction root."""
    deb = cache / "debs" / Path(fields["Filename"]).name
    fetch(f"{mirror}/{fields['Filename']}", deb)
    expected_size = int(fields["Size"])
    if deb.stat().st_size != expected_size:
        raise SystemExit(
            f"{package}: size mismatch, expected {expected_size}, got {deb.stat().st_size}"
        )
    digest = sha256(deb)
    if digest != fields["SHA256"]:
        raise SystemExit(f"{package}: SHA-256 mismatch, expected {fields['SHA256']}, got {digest}")
    # The extraction root is keyed by the verified digest, not by the package
    # name. Keyed by name, a root left by an earlier run — or by a run before the
    # lock existed — would be measured instead of the bytes that were just
    # verified, and print_table would label those stale bytes with the lock's
    # version. Keyed by digest, a new version always extracts into a new root.
    root = cache / "root" / digest
    # An existence check is not a completeness check. A root left by an
    # interrupted extraction is present and incomplete, and measuring it shrinks
    # the corpus without saying so: one such root reported 21,093 of 228,047
    # functions and looked like a measurement. The marker is written only after
    # dpkg-deb returned successfully, and it carries the size and digest this run
    # verified, so a root is usable only if it was produced from these bytes.
    marker = root / "barzek-extraction"
    record = f"size\t{expected_size}\nsha256\t{digest}\n"
    if root.exists():
        if not marker.is_file() or marker.read_text() != record:
            raise SystemExit(
                f"{package}: the extraction root {root} has no marker for size "
                f"{expected_size} and sha256 {digest}. A root extracted before this marker "
                f"existed looks exactly like this and is not corrupt - deleting it costs one "
                f"re-extraction. Remove that directory and run again; measuring it would "
                f"report a smaller corpus rather than an error."
            )
        return root
    root.mkdir(parents=True, exist_ok=True)
    run(["dpkg-deb", "-x", str(deb), str(root)])
    # The marker proves the extraction ran to completion against the bytes the
    # lock names. It does not prove those files are still intact afterwards: a
    # file truncated inside a marked root is accepted here, because re-verifying
    # every extracted file costs as much as the extraction itself. That limit is
    # stated rather than hidden; the case it lets through is caught where it
    # shows, as a library that yields no functions at all.
    marker.write_text(record)
    return root


def find_library(root: Path, package: str, expected: str) -> Path:
    """Pick the shared object the lock names for this package."""
    candidates = sorted(root.rglob(f"{expected}*"))
    real = [path for path in candidates if not path.is_symlink()]
    if not real:
        raise SystemExit(f"{package}: no {expected} under {root}")
    # Prefer the file the versioned name points at: the largest real file.
    return max(real, key=lambda path: path.stat().st_size)


def manifest_symbol_count(path: Path) -> int:
    """Symbol rows in a manifest: the functions the run will actually measure."""
    header = {"library", "package", "deb_sha256", "image"}
    count = 0
    for line in path.read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        if line.split("\t")[0] in header:
            continue
        count += 1
    return count


def libraries_without_functions(manifests: list[Path]) -> list[str]:
    """Libraries that contributed no functions at all, by label."""
    return [path.stem for path in manifests if manifest_symbol_count(path) == 0]


def warn_empty_manifests(manifests: list[Path]) -> None:
    """Say plainly when a library contributed nothing.

    A library with no functions is reported as `0 of 0`, which reads like a
    measurement. It is how a truncated libwebkit2gtk looked like one, so it is
    named as a warning before the report is printed and the totals are called
    what they are: smaller than the corpus.
    """
    empty = libraries_without_functions(manifests)
    if not empty:
        return
    print(
        f"warning: {len(empty)} of {len(manifests)} libraries yielded 0 functions "
        f"({', '.join(empty)}). The totals below are smaller than the corpus and are not a "
        f"measurement: each of those manifests names no functions, which is a broken "
        f"extraction or an empty name list. Fix that and run again.",
        file=sys.stderr,
    )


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


def got_slots(library: Path) -> list[tuple[int, int, str]]:
    """The GOT slots this object's relocation tables name, and what they hold.

    This is a **model of what the runtime loader would write, not a run of it**.
    The loader refuses these images before it writes anything (the corpus
    libraries carry `TLS_TPREL64`, which is M5's), so there is no load to observe
    and nothing to duplicate: the classification is the only computation there
    is. It lives here, in the census, and nowhere else; the runtime path records
    slots from the loader's own write and never from this.

    A `GLOB_DAT` or `JUMP_SLOT` entry writes the symbol's address into the word
    at its offset, so the slot's value is the symbol's value in this object.
    A symbol this object does not define has no value here - the loader would
    bind it from another object - and it is recorded as zero, which the
    translator refuses by name rather than guessing.
    """
    output = run(["readelf", "-rW", str(library)]).stdout
    slots: list[tuple[int, int, str]] = []
    for line in output.splitlines():
        parts = line.split()
        if len(parts) < 4:
            continue
        kind = parts[2]
        if kind not in ("R_AARCH64_GLOB_DAT", "R_AARCH64_JUMP_SLOT"):
            continue
        try:
            place = int(parts[0], 16)
            value = int(parts[3], 16)
        except ValueError:
            continue
        name = parts[4] if len(parts) > 4 else ""
        slots.append((place, value, name))
    return slots


def write_manifest(
    path: Path,
    library: Path,
    label: str,
    package: str,
    digest: str,
    symbols: list[tuple[str, int, int]],
    slots: list[tuple[int, int, str]] | None = None,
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
    for place, value, name in slots or []:
        # A model of what the loader would write into the slot, derived from the
        # relocation table. `real_coverage` says so in its own output, and no
        # runtime path reads a slot from here.
        lines.append(f"slot\t0x{place:x}\t0x{value:x}\t{name}")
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
    lock: dict[str, dict[str, str]], only: list[str], cache: Path
) -> list[Path]:
    manifests = []
    for package in only:
        fields = lock[package]
        root = extract(package, fields, cache)
        library = find_library(root, package, fields["Library"])
        symbols = function_symbols(library)
        slots = got_slots(library)
        label = library.name
        manifest = write_manifest(
            cache / f"{package}.manifest",
            library,
            label,
            f"{package} {fields['Version']}",
            fields["SHA256"],
            symbols,
            slots,
        )
        print(
            f"{package} {fields['Version']}: {len(symbols)} exported functions in {library.name}",
            file=sys.stderr,
        )
        manifests.append(manifest)
    return manifests


def corpus2_manifests(
    rows: list[dict[str, str]], mirror: str, cache: Path
) -> list[Path]:
    manifests = []
    for fields in rows:
        package = fields["Package"]
        root = extract(package, fields, cache, mirror)
        library = find_library(root, package, fields["Library"])
        symbols = function_symbols(library)
        slots = got_slots(library)
        manifest = write_manifest(
            cache / f"{package}-{fields['Library']}.manifest",
            library,
            fields["Library"],
            f"{package} {fields['Version']}",
            fields["SHA256"],
            symbols,
            slots,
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


def validate_blocked_records(report: dict, source: str) -> None:
    """Refuse a report whose per-function record does not name every blocked function.

    A record that nothing checks is a record that can go malformed and stay
    malformed, and this one exists to be the only surviving identity of the
    functions a row counts: once the decoder accepts the word, the row that
    counted them changes its name and they cannot be found from a count. So the
    array has to be present, to hold one record per function the report counts
    as blocked, and every record has to carry the library, the symbol and the
    offset.

    The cause set may be empty. A function can be blocked with no single word
    explaining it, and that is a shape of the corpus rather than a defect in the
    record: the identity is what has to survive. The report says how many
    records carry none, and that number has to agree with the records.

    This is a gate, not a note. The corpus job runs it as a step that obeys its
    status, so a report whose three buckets do not reconcile the total fails the
    job. It used to be run for its side effect with its status discarded, which
    made it the one check in the set that could not fail the build - and a check
    that cannot fail is not a check, whatever the comment above it says.
    """
    records = report.get("blocked_functions")
    if not isinstance(records, list):
        raise SystemExit(
            f"{source}: the report carries no blocked_functions array, so the functions it "
            "counts as blocked cannot be named"
        )
    total = report.get("total")
    if not isinstance(total, dict):
        raise SystemExit(f"{source}: the report has no totals to check the record against")
    functions, lowered = total.get("functions"), total.get("lowered")
    if not isinstance(functions, int) or not isinstance(lowered, int):
        raise SystemExit(f"{source}: the report has no function totals to check the record against")

    problems: list[str] = []
    for index, record in enumerate(records):
        if not isinstance(record, dict):
            problems.append(f"record {index} is not an object")
            continue
        for field in ("library", "symbol"):
            value = record.get(field)
            if not isinstance(value, str) or not value.strip():
                problems.append(f"record {index} has no {field}")
        if not isinstance(record.get("offset"), int):
            problems.append(f"record {index} has no integer offset")
        causes = record.get("causes")
        if not isinstance(causes, list):
            problems.append(f"record {index} has no cause set")
        elif not all(isinstance(cause, str) and cause.strip() for cause in causes):
            problems.append(f"record {index} carries an empty cause")
    if problems:
        shown = "; ".join(problems[:5])
        more = "" if len(problems) <= 5 else f" (and {len(problems) - 5} more)"
        raise SystemExit(f"{source}: the blocked_functions record is malformed: {shown}{more}")

    unattributed = sum(1 for record in records if not record.get("causes"))
    declared = report.get("blocked_functions_without_cause")
    if not isinstance(declared, int):
        raise SystemExit(
            f"{source}: the report does not say how many blocked functions have no cause, so a "
            "record with an empty set cannot be told from one that lost its causes"
        )
    if declared != unattributed:
        raise SystemExit(
            f"{source}: {declared} blocked functions are declared without a cause but "
            f"{unattributed} records carry an empty cause set"
        )

    # Three buckets, not two. A function is lowered, blocked with a record, or a
    # disagreement - lowered by the verdict and blocked by the word scan at once - and
    # the disagreement is recorded rather than netted out, which is what
    # docs/FINDINGS.md finding 8 established. This check used to assert
    # `records == functions - lowered`, a two-bucket identity on a three-bucket
    # instrument, so it failed by exactly the number of disagreements on a corpus whose
    # every function was accounted for. The replacement is stricter, not looser: the
    # three buckets have to sum to the total, and a function in none of them is named
    # as the residual.
    disagreements = report.get("disagreements")
    if not isinstance(disagreements, list):
        raise SystemExit(
            f"{source}: the report carries no disagreements array, so a function that is "
            "lowered and blocked at once cannot be told from one that is missing"
        )
    accounted = lowered + len(records) + len(disagreements)
    if accounted != functions:
        residual = functions - accounted
        # The sign says which fault it is, and the sentence has to say it too. A
        # positive residual is a function in none of the buckets; a negative one is a
        # function counted in more than one. Both used to read "in none of the three
        # buckets", which named the wrong fault for exactly half the cases it fires on.
        if residual > 0:
            which = f"{residual} function(s) are in none of the three buckets"
        else:
            which = f"{-residual} function(s) are counted in more than one bucket"
        raise SystemExit(
            f"{source}: {functions} functions but {lowered} lowered + {len(records)} "
            f"blocked-function records + {len(disagreements)} disagreement(s) = {accounted}; "
            f"{which}"
        )


def print_table(report: dict, label: str = "Debian trixie, arm64") -> None:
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
    # The reconciliation prints whether or not it holds. A passing run that says
    # nothing about the three buckets leaves the reader to infer that the identity was
    # checked from the absence of a failure, which is the shape this report exists to
    # stop: the numbers are printed, so the proof travels in the log of every run and
    # not only in the log of the run that failed.
    records = report.get("blocked_functions") or []
    disagreements = report.get("disagreements") or []
    accounted = total["lowered"] + len(records) + len(disagreements)
    print()
    print(
        f"reconciled: {total['functions']} functions = {total['lowered']} lowered"
        f" + {len(records)} blocked-function records"
        f" + {len(disagreements)} disagreement(s) = {accounted}"
        f" (residual {total['functions'] - accounted})"
    )
    print()
    print(f"corpus pinned by SHA-256 ({label}):")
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
    parser.add_argument(
        "--lock",
        help="a pre-registered corpus lock (scripts/corpus-2.lock); needs --distribution",
    )
    parser.add_argument(
        "--distribution",
        help="which block of --lock to measure; blocks are never pooled",
    )
    parser.add_argument("--check", action="store_true", help="run the example's self test")
    parser.add_argument(
        "--update-lock",
        action="store_true",
        help="rewrite scripts/corpus.lock from the live Debian index",
    )
    arguments = parser.parse_args()

    cache = Path(arguments.cache)
    cache.mkdir(parents=True, exist_ok=True)

    if arguments.distribution and not arguments.lock:
        parser.error("--distribution needs --lock: a distribution names a block of a lock")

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
    elif arguments.lock:
        if not arguments.distribution:
            parser.error("--lock needs --distribution")
        if arguments.json_out == str(CACHE / "blocker-report.json"):
            arguments.json_out = str(cache / f"blocker-report-{arguments.distribution}.json")
        order, blocks, mirrors = load_corpus_lock(Path(arguments.lock))
        if arguments.distribution not in blocks:
            parser.error(
                f"{arguments.lock} has no block {arguments.distribution!r}; it has {order}"
            )
        manifests = corpus2_manifests(
            blocks[arguments.distribution], mirrors[arguments.distribution], cache
        )
    else:
        if arguments.update_lock:
            update_lock(LOCK)
        lock = load_lock(LOCK)
        manifests = corpus_manifests(lock, arguments.library or CORPUS, cache)

    # Before the example prints anything: a reader who sees a table first has
    # already read it as a measurement.
    warn_empty_manifests(manifests)

    command = [str(example_binary())]
    for manifest in manifests:
        command += ["--manifest", str(manifest)]
    command += ["--json-out", arguments.json_out, "--top", str(arguments.top)]
    print(run(command).stdout)
    report = json.loads(Path(arguments.json_out).read_text())
    # Before the file is rewritten or a table is printed: a report whose record
    # is short has already failed at the thing the record exists for.
    validate_blocked_records(report, str(arguments.json_out))
    label = (
        f"{arguments.distribution}, arm64, pre-registered corpus"
        if arguments.lock
        else "Debian trixie, arm64"
    )
    # A zero-function library qualifies every total above it, so it travels with
    # the numbers instead of only in the warning: whatever reads this file has to
    # tell a complete corpus from a short one without parsing prose.
    report["libraries_without_functions"] = libraries_without_functions(manifests)
    if arguments.lock:
        # The JSON has to say which corpus it measured, or two runs sit side by side
        # and nothing in the file tells them apart.
        lock_path = Path(arguments.lock)
        report["corpus"] = {
            "lock": str(lock_path),
            "lock_sha256": sha256(lock_path),
            "distribution": arguments.distribution,
        }
    Path(arguments.json_out).write_text(json.dumps(report, indent=2) + "\n")
    unattributed = [
        f"{record['library']}:{record['symbol']}"
        for record in report["blocked_functions"]
        if not record["causes"]
    ]
    print(
        f"blocked functions recorded: {len(report['blocked_functions'])}; "
        f"with no cause: {len(unattributed)}"
        + (f" ({', '.join(unattributed)})" if unattributed else "")
    )
    print_table(report, label)
    print(f"json: {arguments.json_out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
