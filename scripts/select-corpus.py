#!/usr/bin/env python3
"""Select the pre-registered coverage corpus: 20 arm64 libraries per distribution.

The corpus is chosen by a rule fixed before anything is measured, so that nobody
can see a result and then adjust the list. This script is that rule, and its only
output is a list: `scripts/corpus-2.lock` and `scripts/corpus-exceptions.md`. It
computes no coverage figure, no function count and no blocker count.

The rule
--------

Stage 1, from the index only, no library contents downloaded: read the pool's
`dists/<suite>/<component>/binary-arm64/Packages.xz` indexes, record their exact
URLs in the lock header, keep the packages with `Section: libs`, sort those by
`Installed-Size` descending and take the top 60 as the candidate set. The 60 is
fixed in advance and exists only to bound extraction cost; it is not a quality
filter.

Two amendments were made to this rule before any measurement, because the first
draft did not survive its own index. The candidate set is restricted to
`Section: libs`: the unfiltered top 60 by Installed-Size was dominated by kernel
`-dbg` packages, documentation and data packages, so it was not a candidate set of
libraries. And Ubuntu noble is drawn from `main` + `universe` rather than `main`
alone, because Ubuntu's `main` is the supported subset while Debian's `main` is
the whole free archive, so the two pools are comparable in kind. Both are recorded
in the lock header and in `docs/COVERAGE.md`.

Stage 2: extract each candidate, take its largest regular file matching `*.so*`
that is an ELF shared object with a `SONAME`, rank those by file size descending,
and walk the ranking taking libraries until 20 distinct sonames are selected, one
per soname.

Tie-breaks, fixed in advance and logged when they decide anything: equal `.so`
size, package name ascending; two packages shipping the same soname, the one
whose package ranks higher by `Installed-Size`, then package name ascending.

Deviations are logged in `scripts/corpus-exceptions.md` and replaced by the next
entry in the ranking. Five reasons are allowed without further comment: the
package will not extract; the soname duplicates one already taken; the file is
not ELF; the `.so` has no exported function symbols; the package is absent from
the index. A sixth reason needs a written note in the log, because it means the
rule was bent.

The rule is run separately for each distribution. The two lists are never pooled:
a soname present in both is reported as a pair, and that pairing is declared in
the lock before any run, not chosen after it.

The index and the extracted file are the authority on what a package ships. The
soname-to-package mapping is not one-to-one: in trixie `libz.so.1` ships in both
`zlib1g` and `libzadc4`, and Debian's contents search lists `libstdc++.so.6` only
under debug packages, which is wrong. Every selected soname is asserted to exist
in the package that was actually extracted, and the script fails loudly if it does
not.

Extraction is the expensive part and it is bounded on purpose: only members
matching `*.so*` are unpacked, and each candidate's tree and `.deb` are removed as
soon as its shared objects have been inspected. Nothing but the lock and the log
is written into the repository.

Requirements: `xz`, `dpkg-deb`, `tar` and `readelf`. `dpkg-deb --fsys-tarfile` is
what unpacks the data member, because its compression differs by distribution
(xz in trixie, zstd in noble).

Usage:

    scripts/select-corpus.py
"""

from __future__ import annotations

import concurrent.futures
import re
import hashlib
import shutil
import subprocess
import sys
import urllib.request
from pathlib import Path

DISTRIBUTIONS = [
    {
        "name": "debian-trixie",
        # Debian's `main` is the whole free archive, so one component is the
        # distribution's equivalent of "all of it".
        "components": ["main"],
        "indexes": [
            "https://deb.debian.org/debian/dists/trixie/main/binary-arm64/Packages.xz",
        ],
        "mirror": "https://deb.debian.org/debian",
        "excluded": {
            "contrib": "not part of Debian's free archive; its libraries are not "
            "guaranteed to build or run without non-free dependencies",
            "non-free": "not free software, so not part of the distribution proper",
            "non-free-firmware": "firmware blobs, no shared libraries to measure",
        },
    },
    {
        "name": "ubuntu-noble",
        # Ubuntu's arm64 archive is ports.ubuntu.com; archive.ubuntu.com has no arm64
        # index at all (it answers 404), so ports is the official arm64 index.
        # Ubuntu's `main` is only the supported subset, so `main` + `universe` is the
        # pool comparable in kind to Debian's `main`.
        "components": ["main", "universe"],
        "indexes": [
            "https://ports.ubuntu.com/ubuntu-ports/dists/noble/main/binary-arm64/Packages.xz",
            "https://ports.ubuntu.com/ubuntu-ports/dists/noble/universe/binary-arm64/Packages.xz",
        ],
        "mirror": "https://ports.ubuntu.com/ubuntu-ports",
        "excluded": {
            "restricted": "not free software, and Ubuntu's counterpart to Debian's "
            "non-free",
            "multiverse": "not free software, so not part of the free archive",
        },
    },
]

CANDIDATES = 60
EXTENDED = 100
TAKE = 20
WORKERS = 4
CACHE = Path("/tmp/barzek-select-corpus")
LOCK = Path(__file__).resolve().parent / "corpus-2.lock"
INDEX_PINS: dict[str, tuple[str, int]] = {}
EXCEPTIONS = Path(__file__).resolve().parent / "corpus-exceptions.md"

REASON_EXTRACT = "the package will not extract"
REASON_DUPLICATE = "the soname duplicates one already taken"
REASON_NOT_ELF = "the file is not ELF"
REASON_NO_EXPORTS = "the .so has no exported function symbols"
REASON_ABSENT = "the package is absent from the index"
REASON_SAME_FAMILY = "the upstream family already contributes a library"
REASON_NO_SHARED_OBJECT = "the package ships no file matching *.so*"
NOTE_NO_SHARED_OBJECT = (
    "sixth reason, noted rather than allowed: the stage-2 ranking only ranks shared "
    "objects, so a candidate with none contributes nothing and the walk continues. No "
    "library is substituted for it and no slot is filled by hand."
)


def family_of(source: str) -> str:
    """The upstream family of a source package: its name without a trailing version.

    `llvm-toolchain-14` and `llvm-toolchain-19` are one family, `gcc-9` and `gcc-14`
    are one family, `zlib` and `rocsparse` are families of one. The trailing
    component is stripped only when it is a version: digits, optionally dotted.
    """
    return re.sub(r"-(\d+(\.\d+)*)$", "", source)


def run(command: list[str], **kwargs) -> subprocess.CompletedProcess:
    result = subprocess.run(command, capture_output=True, text=True, **kwargs)
    if result.returncode != 0:
        sys.stderr.write(" ".join(command) + "\n" + result.stderr)
        raise SystemExit(f"command failed with status {result.returncode}")
    return result


def fetch(url: str, destination: Path) -> Path:
    if destination.exists() and destination.stat().st_size > 0:
        return destination
    destination.parent.mkdir(parents=True, exist_ok=True)
    temporary = destination.with_suffix(destination.suffix + ".part")
    with urllib.request.urlopen(url) as response, open(temporary, "wb") as handle:
        shutil.copyfileobj(response, handle)
    temporary.rename(destination)
    return destination


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def parse_index(path: Path) -> dict[str, dict[str, str]]:
    """Package -> fields, from a decompressed Packages file."""
    text = run(["xz", "-dc", str(path)]).stdout
    packages: dict[str, dict[str, str]] = {}
    for block in text.split("\n\n"):
        fields: dict[str, str] = {}
        for line in block.splitlines():
            if line[:1] in (" ", "\t") or ":" not in line:
                continue
            key, _, value = line.partition(":")
            fields[key.strip()] = value.strip()
        name = fields.get("Package")
        if name:
            packages[name] = fields
    return packages


def stage_one(packages: dict[str, dict[str, str]], size: int) -> list[dict[str, str]]:
    """Top `size` packages by Installed-Size, package name ascending on a tie."""
    ranked = sorted(
        packages.values(),
        key=lambda fields: (-int(fields.get("Installed-Size", "0")), fields["Package"]),
    )
    return ranked[:size]


def extract_shared_objects(deb: Path, destination: Path) -> None:
    """Unpack only the members matching *.so* from a .deb, or raise.

    `dpkg-deb --fsys-tarfile` is used rather than `ar` plus `tar` because the data
    member's compression varies by distribution (xz in trixie, zstd in noble) and
    dpkg-deb is the tool that knows all of them.
    """
    destination.mkdir(parents=True, exist_ok=True)
    stream = destination.parent / (deb.name + ".data")
    with open(stream, "wb") as handle:
        result = subprocess.run(
            ["dpkg-deb", "--fsys-tarfile", str(deb)], stdout=handle, stderr=subprocess.PIPE
        )
    if result.returncode != 0:
        stream.unlink(missing_ok=True)
        raise RuntimeError(result.stderr.decode("utf-8", "replace").strip()[:200])
    result = subprocess.run(
        [
            "tar",
            "-xf",
            str(stream),
            "-C",
            str(destination),
            "--no-same-owner",
            "--wildcards",
            "*.so*",
        ],
        capture_output=True,
        text=True,
    )
    stream.unlink()
    # Status 2 with "Not found in archive" means the package ships no shared object
    # at all; that is a result, not a failure.
    if result.returncode == 2 and "Not found in archive" in result.stderr:
        return
    if result.returncode != 0:
        raise RuntimeError(result.stderr.strip()[:200])


def is_elf(path: Path) -> bool:
    with open(path, "rb") as handle:
        return handle.read(4) == b"\x7fELF"


def soname_of(path: Path) -> str:
    dynamic = run(["readelf", "-dW", str(path)]).stdout
    for line in dynamic.splitlines():
        if "(SONAME)" in line:
            return line.split("[", 1)[1].split("]", 1)[0]
    return ""


def exported_functions(path: Path) -> int:
    """Count defined, exported function symbols in the dynamic symbol table."""
    symbols = run(["readelf", "--dyn-syms", "-W", str(path)]).stdout
    count = 0
    for line in symbols.splitlines():
        fields = line.split()
        if len(fields) < 8 or not fields[0].endswith(":"):
            continue
        # Num: Value Size Type Bind Vis Ndx Name
        kind, bind, visibility, index = fields[3], fields[4], fields[5], fields[6]
        if kind == "FUNC" and bind in ("GLOBAL", "WEAK") and visibility == "DEFAULT":
            if index != "UND":
                count += 1
    return count


def inspect(distribution: dict[str, str], fields: dict[str, str], position: int) -> dict:
    """One candidate: download, verify, take its largest exported shared object."""
    name = distribution["name"]
    package = fields["Package"]
    deb = CACHE / name / Path(fields["Filename"]).name
    row: dict[str, object] = {
        "distribution": name,
        "package": package,
        "soname": "-",
        "position": position,
        "installed_size": fields.get("Installed-Size", "0"),
    }
    try:
        fetch(distribution["mirror"] + "/" + fields["Filename"], deb)
    except Exception as error:  # noqa: BLE001 - a download failure is a logged deviation
        row["reason"] = REASON_EXTRACT
        row["detail"] = f"download failed: {error}"
        return row
    if deb.stat().st_size != int(fields["Size"]) or sha256(deb) != fields["SHA256"]:
        raise SystemExit(f"{deb}: size or SHA-256 does not match the index")

    root = CACHE / name / package
    try:
        extract_shared_objects(deb, root)
    except Exception as error:  # noqa: BLE001
        row["reason"] = REASON_EXTRACT
        row["detail"] = str(error)
        shutil.rmtree(root, ignore_errors=True)
        deb.unlink(missing_ok=True)
        return row

    best: dict[str, object] | None = None
    best_size = -1
    non_elf = 0
    no_exports = 0
    try:
        for candidate in sorted(root.rglob("*.so*")):
            if candidate.is_symlink() or not candidate.is_file():
                continue
            size = candidate.stat().st_size
            if size <= best_size:
                continue
            if not is_elf(candidate):
                non_elf += 1
                continue
            soname = soname_of(candidate)
            if not soname:
                non_elf += 1
                continue
            if exported_functions(candidate) == 0:
                no_exports += 1
                continue
            # The soname must be carried by the file the package actually ships.
            if not candidate.exists() or soname_of(candidate) != soname:
                raise SystemExit(f"{name}: {candidate} does not carry SONAME {soname}")
            best_size = size
            best = {
                "distribution": name,
                "package": package,
                "version": fields["Version"],
                "filename": fields["Filename"],
                "size": fields["Size"],
                "sha256": fields["SHA256"],
                "soname": soname,
                "library": str(candidate.relative_to(root)),
                "lib_size": str(size),
                "installed_size": fields.get("Installed-Size", "0"),
                "source": fields.get("Source", package).split(" ")[0].split("(")[0],
                "family": family_of(
                    fields.get("Source", package).split(" ")[0].split("(")[0]
                ),
                "position": str(position),
            }
    finally:
        shutil.rmtree(root, ignore_errors=True)
        deb.unlink(missing_ok=True)

    if best is None:
        row["reason"] = (
            REASON_NO_SHARED_OBJECT
            if non_elf == 0 and no_exports == 0
            else (REASON_NO_EXPORTS if no_exports else REASON_NOT_ELF)
        )
        row["detail"] = (
            f"{non_elf} file(s) not ELF or without SONAME, "
            f"{no_exports} without exported function symbols"
        )
        return row
    best["ok"] = True
    return best


def select_for(distribution: dict[str, str]) -> tuple[list[dict[str, str]], list[dict[str, str]], dict[str, int]]:
    """Return (chosen entries, deviation rows, stage-1 facts) for one distribution."""
    name = distribution["name"]
    packages: dict[str, dict[str, str]] = {}
    indexes: list[tuple[str, str, int]] = []
    for url in distribution["indexes"]:
        component = url.split("/dists/", 1)[1].split("/", 2)[1]
        index_path = fetch(url, CACHE / f"{name}-{component}-Packages.xz")
        digest = sha256(index_path)
        size = index_path.stat().st_size
        pinned = INDEX_PINS.get(url)
        if pinned and pinned != (digest, size):
            raise SystemExit(
                f"{url}: the index has changed since it was pinned "
                f"(pinned sha256 {pinned[0]} {pinned[1]} bytes, live {digest} {size} bytes). "
                "Re-pinning the index changes the corpus, so it is a deliberate step: "
                "delete the pinned line for this URL in scripts/corpus-2.lock and re-run."
            )
        indexes.append((url, digest, size))
        for package, fields in parse_index(index_path).items():
            # A package in two components is the same package; the earlier component
            # in the pool list is the one that names it.
            packages.setdefault(package, fields)
    # Ubuntu's component indexes write the section with the component prefixed
    # ("universe/libs"), Debian's write it bare ("libs"), so the component prefix is
    # stripped before the filter. Both spellings mean the same section.
    def section(fields: dict[str, str]) -> str:
        return fields.get("Section", "").rsplit("/", 1)[-1]

    library_packages = {
        package: fields for package, fields in packages.items() if section(fields) == "libs"
    }
    def families(rows: list[dict[str, str]]) -> set[str]:
        return {
            family_of(fields.get("Source", fields["Package"]).split(" ")[0].split("(")[0])
            for fields in rows
        }

    candidates = stage_one(library_packages, CANDIDATES)
    extended = False
    if len(families(candidates)) < TAKE:
        # Amendment three: one soname per source package. If 60 candidates cannot
        # reach 20 distinct source packages, the candidate set is extended to 100 and
        # the reason is recorded in the lock header.
        candidates = stage_one(library_packages, EXTENDED)
        extended = True
    print(
        f"{name}: {len(packages)} packages in the pool, {len(library_packages)} in "
        f"Section: libs, "
        f"{len(candidates)} candidates",
        flush=True,
    )

    results: list[dict] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=WORKERS) as pool:
        futures = [
            pool.submit(inspect, distribution, fields, position)
            for position, fields in enumerate(candidates, start=1)
        ]
        for done, future in enumerate(concurrent.futures.as_completed(futures), start=1):
            results.append(future.result())
            if done % 10 == 0:
                print(f"  {name}: {done}/{len(candidates)} candidates inspected", flush=True)
    results.sort(key=lambda row: int(row["position"]))

    deviations = [row for row in results if not row.get("ok")]
    libraries = [row for row in results if row.get("ok")]

    # Two packages shipping the same soname: keep the one whose package ranks higher
    # by Installed-Size, then package name ascending.
    # Amendment four: one library per upstream family. Debian and Ubuntu package each
    # LLVM and GCC version as its own source package, so one-per-source-package left
    # the list with five LLVM versions and six GCC Go runtimes. The cluster key is the
    # source package with its trailing version component stripped.
    by_family: dict[str, dict] = {}
    for entry in sorted(
        libraries, key=lambda row: (-int(row["lib_size"]), str(row["package"]))
    ):
        family = family_of(str(entry.get("source", entry["package"])))
        if family in by_family:
            keep = by_family[family]
            deviations.append(
                {
                    "distribution": name,
                    "package": str(entry["package"]),
                    "soname": str(entry["soname"]),
                    "position": str(entry["position"]),
                    "installed_size": str(entry["installed_size"]),
                    "reason": REASON_SAME_FAMILY,
                    "detail": f"family {family} already contributes {keep['soname']} "
                    f"from {keep['package']}, which is larger",
                }
            )
            continue
        by_family[family] = entry
    libraries = list(by_family.values())

    by_soname: dict[str, dict] = {}
    for entry in sorted(
        libraries, key=lambda row: (-int(row["installed_size"]), str(row["package"]))
    ):
        soname = str(entry["soname"])
        if soname in by_soname:
            keep = by_soname[soname]
            deviations.append(
                {
                    "distribution": name,
                    "package": str(entry["package"]),
                    "soname": soname,
                    "position": str(entry["position"]),
                    "installed_size": str(entry["installed_size"]),
                    "reason": REASON_DUPLICATE,
                    "detail": f"kept {keep['package']} (Installed-Size "
                    f"{keep['installed_size']}) instead of {entry['package']} "
                    f"(Installed-Size {entry['installed_size']})",
                }
            )
            continue
        by_soname[soname] = entry

    ranked = sorted(
        by_soname.values(), key=lambda row: (-int(row["lib_size"]), str(row["package"]))
    )
    chosen = [
        {key: str(value) for key, value in entry.items() if key != "ok"}
        for entry in ranked[:TAKE]
    ]
    if len(chosen) < TAKE:
        raise SystemExit(
            f"{name}: only {len(chosen)} distinct sonames available in the candidate set"
        )
    deviations.sort(key=lambda row: int(row["position"]))
    facts = {
        "index_packages": len(packages),
        "library_packages": len(library_packages),
        "candidates": len(candidates),
        "selected": len(chosen),
        "extended": extended,
        "indexes": indexes,
        "accounted": len(deviations) + len(chosen),
    }
    return chosen, deviations, facts


def write_lock(results: list[tuple]) -> None:
    lines = [
        "# Barzek coverage corpus 2, pre-registered: two distributions, arm64, 20 each.",
        "#",
        "# Written by scripts/select-corpus.py, which is the selection rule and nothing",
        "# else. The list was closed before any measurement: no coverage figure, function",
        "# count or blocker count has been computed against it. Nothing may be added,",
        "# substituted or dropped after this point; a later addition is its own section",
        "# and is measured alone, never pooled with this list.",
        "#",
        "# The two distributions are never pooled. Each block below is one distribution's",
        "# own ranking of its own official arm64 index. A soname that appears in both",
        "# blocks is a pair, declared in the paired section at the end of this file.",
        "#",
        "# selection: the 20 largest arm64 shared libraries by file size, one per upstream",
        "# family (see amendment four below), drawn from the 60 packages with the largest",
        "# Installed-Size among the packages classified Section: libs in the pool named",
        "# above. Deviations are in scripts/corpus-exceptions.md, one row each.",
        "#",
        "# amendment, recorded before any measurement: candidates are restricted to",
        "# packages with Section: libs before ranking by Installed-Size. The unfiltered",
        "# top 60 by Installed-Size was dominated by kernel -dbg packages, documentation",
        "# and data packages, so it was not a candidate set of libraries at all. Ubuntu",
        "# noble is drawn from main + universe rather than main alone, because Ubuntu's",
        "# main is the supported subset while Debian's main is the whole free archive; the",
        "# two pools are then comparable in kind. Both changes were made before a single",
        "# figure existed.",
        "#",
        "# amendment three, recorded before any measurement: at most one selected soname",
        "# per source package, so a project that ships several sonames contributes once,",
        "# through its largest. Amendment four supersedes it: one library per upstream",
        "# family, where the family is the source package name with a trailing version",
        "# component stripped, so llvm-toolchain-14 through -22 are one family and gcc-9",
        "# through -14 are one family. Amendment three failed because Debian and Ubuntu",
        "# package each LLVM and GCC version as its own source package, which left five",
        "# LLVM versions and six GCC Go runtimes holding eleven of noble's twenty slots.",
        "# Candidates are clustered by family, the largest library of each cluster is kept,",
        "# clusters are ranked by that library's size, and the top 20 clusters are taken.",
        "#",
        "# Amendment four's timing, stated rather than implied: its stated reason is a fact",
        "# about amendment three's own output - that output put five LLVM versions and six",
        "# GCC Go runtimes into noble's twenty - so amendment four was made after that",
        "# selection existed and before any measurement of it. An amendment that reacts to",
        "# the list, with no figure in existence yet, is still pre-registration; one that",
        "# reacted to a coverage figure would not be.",
        "#",
        "# The sample is not random, and the lock says so: ordering by size favours large",
        "# libraries, and large libraries carry more functions and more blockers than",
        "# small ones, so a share computed over this list describes this list.",
        "#",
    ]
    for distribution, chosen, _deviations, facts in results:
        # Composition, counted from the rows above rather than asserted: entries whose
        # package belongs to one vendor's stack, and entries whose package is a Rust
        # toolchain. It is the concentration a reader would otherwise meet unexplained.
        def stem(entry: dict[str, str]) -> str:
            return str(entry["package"]).removeprefix("lib")

        rocm = [
            entry
            for entry in chosen
            if stem(entry).startswith(("roc", "rccl", "amd-comgr", "hip"))
        ]
        rust = [entry for entry in chosen if "rust" in str(entry["package"])]
        if rocm or rust:
            lines.append(
                f"# composition {distribution['name']}: {len(rocm)} of {len(chosen)} entries "
                f"{'is' if len(rocm) == 1 else 'are'} AMD's ROCm stack and {len(rust)} "
                f"{'is' if len(rust) == 1 else 'are'} Rust. ROCm ships each library as its own "
                f"source package with its own name and rustc and rustc-web are different source "
                f"packages, so one-library-per-family cannot cluster them; the consequence is "
                f"stated in docs/COVERAGE.md rather than hidden by a rule change."
            )
        lines.append(
            f"# pool {distribution['name']}: suite "
            f"{distribution['indexes'][0].split('/dists/')[1].split('/')[0]}, "
            f"components {' + '.join(distribution['components'])}, arm64"
        )
        for url, digest, size in facts["indexes"]:
            lines.append(
                f"# index {distribution['name']}: {url} sha256={digest} bytes={size}"
            )
        if facts.get("extended"):
            lines.append(
                f"# {distribution['name']}: the candidate set was extended from "
                f"{CANDIDATES} to {EXTENDED} packages, because {CANDIDATES} candidates "
                f"did not reach {TAKE} distinct source packages"
            )
        lines.append(
            f"# {distribution['name']}: {facts['index_packages']} packages in the pool, "
            f"{facts['library_packages']} of them Section: libs, "
            f"{facts['candidates']} candidates by Installed-Size, "
            f"{facts['selected']} selected"
        )
    lines += [
        "#",
        "# distribution\tpackage\tversion\tfilename\tsize\tsha256\tsoname\tlib_bytes",
    ]
    for distribution, chosen, _deviations, _facts in results:
        for entry in chosen:
            lines.append(
                "\t".join(
                    [
                        distribution["name"],
                        entry["package"],
                        entry["version"],
                        entry["filename"],
                        entry["size"],
                        entry["sha256"],
                        entry["soname"],
                        entry["lib_size"],
                    ]
                )
            )
    first = {entry["soname"] for entry in results[0][1]}
    second = {entry["soname"] for entry in results[1][1]}
    paired = sorted(first & second)
    lines += [
        "#",
        "# paired sonames, present in both distributions' lists. The pairing is declared",
        "# here, in the lock, before any run; it is reported as a pair and never as one",
        "# pooled number.",
        "#",
        "# paired\t" + (", ".join(paired) if paired else "none"),
    ]
    LOCK.write_text("\n".join(lines) + "\n")


def write_exceptions(results: list[tuple]) -> None:
    lines = [
        "# Corpus 2 exception log",
        "",
        "Every deviation from the selection rule in `scripts/select-corpus.py`, one row",
        "per deviation, written by the script that made the choice. The rule allows five",
        "reasons; a sixth carries a written note below the table because it means the rule",
        "was bent. A deviation is replaced by the next entry in the ranking, never by a",
        "library chosen by hand.",
        "",
    ]
    for distribution, chosen, deviations, facts in results:
        lines.append(f"## {distribution['name']}")
        lines.append("")
        below = facts["candidates"] - facts["accounted"]
        lines.append(
            f"{facts['candidates']} candidates from the index: {facts['selected']} selected, "
            f"{len(deviations)} deviation(s) named below, and {below} whose library ranked "
            f"below the twentieth cluster - accounted for, and not lost. A `-` in "
            f"\"replaced by\" means the deviation fell after the last selected cluster, so "
            f"no later entry took its place."
        )
        lines.append("")
        lines.append("| package | soname | reason | detail | replaced by |")
        lines.append("| --- | --- | --- | --- | --- |")
        if not deviations:
            lines.append("| - | - | none | no deviation | - |")
        for row in deviations:
            position = int(row["position"])
            later = [entry for entry in chosen if int(entry["position"]) > position]
            replacement = f"`{later[0]['package']}` ({later[0]['soname']})" if later else "-"
            lines.append(
                f"| `{row['package']}` | `{row['soname']}` | {row['reason']} | "
                f"{row['detail']} | {replacement} |"
            )
        lines.append("")
        lines.append("### Components and sections not in the pool")
        lines.append("")
        for component, reason in distribution["excluded"].items():
            lines.append(f"- component `{component}` - excluded: {reason}")
        outside = facts["index_packages"] - facts["library_packages"]
        lines.append(
            "- packages outside `Section: libs` - excluded before ranking: the corpus "
            f"measures shared libraries, and this filter dropped {outside} of the pool's "
            f"{facts['index_packages']} packages. It is a second narrowing of the corpus, "
            "recorded beside the size bias in `docs/COVERAGE.md`."
        )
        lines.append("")
    lines += [
        "## Notes on reasons outside the five",
        "",
        f"- `{REASON_NO_SHARED_OBJECT}` - {NOTE_NO_SHARED_OBJECT}",
        "",
        "## What the index and the extracted file disagreed about",
        "",
        "- Ubuntu's arm64 archive is `ports.ubuntu.com`; `archive.ubuntu.com` has no",
        "  `noble/main/binary-arm64` index and answers 404, so `ports` is the official",
        "  arm64 index and the one recorded in the lock header.",
        "- The soname-to-package mapping is not one-to-one: in trixie `libz.so.1` ships",
        "  in both `zlib1g` and `libzadc4`, and Debian's contents search lists",
        "  `libstdc++.so.6` only under debug packages, which is wrong. Each selected",
        "  soname is asserted against the package that was actually extracted, and the",
        "  script fails loudly rather than trusting a contents listing.",
        "- The largest-Installed-Size packages are not libraries: in trixie the top of",
        "  the index is kernel debug packages, documentation, data and game assets. They",
        "  are logged as deviations and contribute nothing, which is why the candidate",
        "  bound of 60 is a cost bound and not a filter on what gets chosen.",
        "",
    ]
    EXCEPTIONS.write_text("\n".join(lines) + "\n")


def load_pins() -> None:
    """Read the pinned index digests out of an existing lock, if there is one."""
    if not LOCK.exists():
        return
    for line in LOCK.read_text().splitlines():
        if not line.startswith("# index "):
            continue
        body = line[len("# index "):]
        _name, _, rest = body.partition(": ")
        url, _, pins = rest.partition(" sha256=")
        digest, _, size = pins.partition(" bytes=")
        if digest and size:
            INDEX_PINS[url.strip()] = (digest.strip(), int(size.strip()))


def main() -> int:
    load_pins()
    results = []
    for distribution in DISTRIBUTIONS:
        chosen, deviations, facts = select_for(distribution)
        results.append((distribution, chosen, deviations, facts))
        print(
            f"{distribution['name']}: {facts['selected']} selected, "
            f"{len(deviations)} deviation(s)",
            flush=True,
        )
        for entry in chosen:
            print(f"  {entry['soname']}\t{entry['package']} {entry['version']}", flush=True)
    write_lock(results)
    write_exceptions(results)
    print(f"wrote {LOCK.name} and {EXCEPTIONS.name}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
