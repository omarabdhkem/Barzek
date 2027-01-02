#!/usr/bin/env python3
"""Build the directory the corpus child is given, and prove it can answer.

The corpus runs five packages. Each is measured; none of them is the whole of
what their objects ask the loader for. zlib's libz cannot find libc in its own
extracted root, and libcrypto cannot find libzstd anywhere, because libzstd1 is
not one of the five. Until it was here, libcrypto's sixteen refusals were
unnamed and read as a translation failure rather than a missing file.

So this script does two jobs, and the second is the one worth keeping:

  1. It builds one directory of sonames - the five measured packages' objects
     and the pinned siblings in scripts/corpus-siblings.lock - and hands that
     directory to the child.
  2. It reads every object's DT_NEEDED and fails when the directory cannot
     answer one. The failure names the soname, the object that wanted it, and
     whether anything in the directory declares it, in the same shape as the
     loader's own missing-object block. A run that stops here stops in seconds
     and says which file is missing, instead of fifteen minutes and a refusal
     count that reads like a translation bug.

The siblings are not subjects. No manifest is written from them, no function of
theirs enters a denominator, and docs/COVERAGE.md does not know they exist.
Adding one is a change to what the set can load, never to what it measures.

A soname resolves when a file in the directory is *named* it and the object that
file leads to *declares* it. Both halves, because the loader opens a name: it does
not read every object's DT_SONAME and pick the one that matches. Four of the
packages ship their soname as a symlink (libz.so.1 -> libz.so.1.3.1,
libstdc++.so.6 -> libstdc++.so.6.0.33, libsqlite3.so.0 -> libsqlite3.so.0.8.6,
libzstd.so.1 -> libzstd.so.1.5.7), so the name exists only if this script creates
it - which is why every object is linked under its basename *and* under its
soname.

This script used to check the declaring half alone, and that cost a corpus run:
33 sonames "answerable", one of them unopenable, and a green check above a run
where 604 of 604 units failed to load for want of libzstd.so.1. A check that asks
a different question from the loader is not a weaker check, it is a check of
something else - and it passes for the wrong reason, which is worse than failing.

Usage, from the repository root, and identical locally and in CI:

  python3 scripts/corpus-siblings.py \
    --root /tmp/barzek-blocker-corpus/root \
    --library-dir /tmp/barzek-libs \
    --siblings-dir /tmp/barzek-siblings

Exit status: 0 every edge resolved, 1 an object asks for a soname nothing
declares, 2 a sibling download did not match its pin.
"""

import argparse
import hashlib
import os
import struct
import subprocess
import sys
import urllib.request

MIRROR = "https://deb.debian.org/debian"
PT_LOAD = 1
PT_DYNAMIC = 2
DT_NULL = 0
DT_NEEDED = 1
DT_STRTAB = 5
DT_SONAME = 14
# The corpus roots also hold gconv, iconv and audit modules: this corpus has 21
# libraries and thousands of charset modules, so an unfiltered walk makes the
# directory unreadable in the log and slow to build.
SKIP = ("/gconv/", "/iconv/", "/audit/")


class NotAnObject(Exception):
    """A file that is not an ELF64 little-endian object."""


def dynamic_strings(path):
    """Return (needed, soname) read from the object's own dynamic section."""
    with open(path, "rb") as handle:
        data = handle.read()
    if data[:4] != b"\x7fELF":
        raise NotAnObject(path)
    if data[4] != 2 or data[5] != 1:
        raise NotAnObject(f"{path} is not a 64-bit little-endian object")
    phoff, = struct.unpack_from("<Q", data, 0x20)
    phentsize, phnum = struct.unpack_from("<HH", data, 0x36)
    loads, dynamic = [], None
    for index in range(phnum):
        at = phoff + index * phentsize
        p_type, = struct.unpack_from("<I", data, at)
        p_offset, p_vaddr = struct.unpack_from("<QQ", data, at + 8)
        p_filesz, = struct.unpack_from("<Q", data, at + 32)
        if p_type == PT_LOAD:
            loads.append((p_vaddr, p_offset, p_filesz))
        elif p_type == PT_DYNAMIC:
            dynamic = (p_offset, p_filesz)
    if dynamic is None:
        raise NotAnObject(f"{path} has no dynamic section")
    entries = []
    offset, size = dynamic
    for at in range(offset, offset + size, 16):
        tag, value = struct.unpack_from("<qQ", data, at)
        if tag == DT_NULL:
            break
        entries.append((tag, value))
    strtab = next((value for tag, value in entries if tag == DT_STRTAB), None)
    if strtab is None:
        raise NotAnObject(f"{path} has no dynamic string table")
    str_offset = None
    for vaddr, p_offset, p_filesz in loads:
        if vaddr <= strtab < vaddr + p_filesz:
            str_offset = p_offset + (strtab - vaddr)
            break
    if str_offset is None:
        raise NotAnObject(f"{path}'s string table is outside every loadable segment")

    def string(at):
        end = data.index(b"\0", str_offset + at)
        return data[str_offset + at:end].decode("ascii", "replace")

    needed = [string(value) for tag, value in entries if tag == DT_NEEDED]
    soname = next((string(value) for tag, value in entries if tag == DT_SONAME), None)
    return needed, soname


def select(root):
    """Every regular object the loader may be asked for, by the corpus's filter."""
    chosen = []
    for directory, _, files in os.walk(root):
        if any(part in directory + "/" for part in SKIP):
            continue
        for name in files:
            path = os.path.join(directory, name)
            if os.path.islink(path) or not os.path.isfile(path):
                continue
            if not (name.endswith(".so") or ".so." in name or name.startswith("ld-linux-")):
                continue
            chosen.append(path)
    return sorted(chosen)


def read_lock(path):
    rows = []
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.rstrip("\n")
            if not line.strip() or line.lstrip().startswith("#"):
                continue
            fields = line.split("\t")
            if len(fields) != 6:
                raise SystemExit(f"{path}: a row must have six tab-separated fields, got {len(fields)}: {line!r}")
            package, version, filename, size, digest, library = fields
            rows.append({"package": package, "version": version, "filename": filename,
                         "size": int(size), "sha256": digest, "library": library})
    return rows


def fetch(row, directory):
    """Download one pinned package and prove it is the one the lock names."""
    name = os.path.basename(row["filename"])
    target = os.path.join(directory, name)
    if os.path.exists(target):
        with open(target, "rb") as handle:
            have = handle.read()
        if len(have) == row["size"] and hashlib.sha256(have).hexdigest() == row["sha256"]:
            return target
        os.unlink(target)
    url = f"{MIRROR}/{row['filename']}"
    print(f"sibling {row['package']} {row['version']}: fetching {url}")
    with urllib.request.urlopen(url, timeout=120) as response:
        body = response.read()
    if len(body) != row["size"]:
        raise SystemExit(f"sibling {row['package']}: {url} is {len(body)} bytes, the lock says {row['size']}")
    got = hashlib.sha256(body).hexdigest()
    if got != row["sha256"]:
        raise SystemExit(f"sibling {row['package']}: {url} has sha256 {got}, the lock says {row['sha256']}")
    with open(target, "wb") as handle:
        handle.write(body)
    return target


def extract(archive, into):
    os.makedirs(into, exist_ok=True)
    subprocess.run(["dpkg-deb", "-x", archive, into], check=True)


def write_document(path, details, provider, rows):
    """Write the enumeration down, in the repository, where the next reader looks."""
    lines = [
        "# What the corpus set asks the loader for",
        "",
        "Every DT_NEEDED edge of every object the corpus run puts in the child's",
        "library directory, at the versions pinned in `scripts/corpus.lock` and",
        "`scripts/corpus-siblings.lock`. It is a property of those pinned versions,",
        "not a measurement: no function count here, and nothing in this file enters a",
        "denominator.",
        "",
        "The five packages in `scripts/corpus.lock` are the subjects. The packages in",
        "`scripts/corpus-siblings.lock` are present so the subjects can load and are",
        "not measured. A soname resolves when a file in the directory is named it and",
        "the object that file leads to declares it - the loader opens a name, so the",
        "declaring half alone is not enough.",
        "",
        "Generated by `scripts/corpus-siblings.py --table-out` - do not edit by hand.",
        "The same script runs in CI before the corpus and fails the job when an edge",
        "here stops resolving, naming the soname and the object that wanted it.",
        "",
        f"{len(details)} objects, {sum(len(n) for _, n, _ in details)} edges.",
        "",
        "| object | asks for | answered by |",
        "| --- | --- | --- |",
    ]
    for object_path, needed, soname in details:
        label = soname or os.path.basename(object_path)
        for name in needed:
            answer = os.path.basename(provider[name]) if name in provider else "**nothing in the set**"
            lines.append(f"| `{label}` | `{name}` | `{answer}` |")
    lines += [
        "",
        "## The siblings, and why they are not subjects",
        "",
        "| package | version | soname it provides |",
        "| --- | --- | --- |",
    ]
    for row in rows:
        lines.append(f"| `{row['package']}` | {row['version']} | `{row['library']}` |")
    lines.append("")
    with open(path, "w", encoding="utf-8") as handle:
        handle.write("\n".join(lines))
    print(f"wrote {path}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", action="append", default=[],
                        help="a directory of already-extracted corpus packages; repeatable")
    parser.add_argument("--library-dir", required=True,
                        help="the directory of sonames the child is given")
    parser.add_argument("--siblings-dir", default=None,
                        help="where the pinned siblings are fetched and extracted")
    parser.add_argument("--lock", default=os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                                       "corpus-siblings.lock"))
    parser.add_argument("--check-only", action="store_true",
                        help="read the library directory as it stands; fetch and extract nothing")
    parser.add_argument("--table-out", default=None,
                        help="write the enumeration to this path as the markdown in "
                             "docs/CORPUS-DEPENDENCIES.md")
    args = parser.parse_args()

    rows = read_lock(args.lock)
    if not args.check_only:
        if args.siblings_dir is None:
            raise SystemExit("--siblings-dir is required unless --check-only is given")
        debs = os.path.join(args.siblings_dir, "debs")
        os.makedirs(debs, exist_ok=True)
        for row in rows:
            archive = fetch(row, debs)
            extract(archive, os.path.join(args.siblings_dir, "root", row["package"]))

    roots = list(args.root)
    if args.siblings_dir and not args.check_only:
        roots.append(os.path.join(args.siblings_dir, "root"))
    objects = []
    if args.check_only:
        # Read the directory as it stands, which is the only thing the child will
        # see: scanning the roots instead would answer for objects the directory
        # never got, which is how a check can pass while the loader fails.
        if not os.path.isdir(args.library_dir):
            raise SystemExit(f"no such directory: {args.library_dir}")
        seen = set()
        for name in sorted(os.listdir(args.library_dir)):
            entry = os.path.join(args.library_dir, name)
            real = os.path.realpath(entry)
            if not os.path.isfile(real) or real in seen:
                continue
            seen.add(real)
            objects.append(real)
    else:
        for root in roots:
            if not os.path.isdir(root):
                raise SystemExit(f"no such directory: {root}")
            objects.extend(select(root))

    os.makedirs(args.library_dir, exist_ok=True)
    if not args.check_only:
        for stale in os.listdir(args.library_dir):
            path = os.path.join(args.library_dir, stale)
            if os.path.islink(path):
                os.unlink(path)
        for path in objects:
            names = [os.path.basename(path)]
            try:
                _, soname = dynamic_strings(path)
            except NotAnObject:
                soname = None
            if soname and soname not in names:
                names.append(soname)
            for name in names:
                link = os.path.join(args.library_dir, name)
                if os.path.lexists(link):
                    continue
                os.symlink(path, link)

    # What the directory can answer, asked the way the loader asks it: is there a
    # file *named* the soname, and does the object it leads to *declare* it? A
    # soname declared by an object nobody can open by that name is not answered -
    # that is the case this script missed once, at the cost of a corpus run.
    provider = {}
    details = []
    for path in objects:
        try:
            needed, soname = dynamic_strings(path)
        except NotAnObject as why:
            print(f"skipped: {why}")
            continue
        details.append((path, needed, soname))
        declared = {os.path.basename(path)}
        if soname:
            declared.add(soname)
        for name in declared:
            entry = os.path.join(args.library_dir, name)
            if not os.path.lexists(entry):
                continue
            try:
                _, target_soname = dynamic_strings(os.path.realpath(entry))
            except NotAnObject:
                continue
            if name in (os.path.basename(os.path.realpath(entry)), target_soname):
                provider[name] = entry

    unresolved = []
    print(f"objects in the directory: {len(details)}")
    print(f"sonames the directory can answer: {len(provider)}")
    print()
    print("what each object asks the loader for:")
    for path, needed, soname in details:
        label = soname or os.path.basename(path)
        for name in needed:
            if name in provider:
                print(f"  {label:28s} -> {name:26s} answered by {os.path.basename(provider[name])}")
            else:
                unresolved.append((name, label))
                print(f"  {label:28s} -> {name:26s} NOT IN THE DIRECTORY")
    print()

    siblings = {row["library"]: row["package"] for row in rows}
    if args.table_out:
        write_document(args.table_out, details, provider, rows)
    if unresolved:
        print(f"and {len(unresolved)} object(s) the set asked for were not in the directory:")
        for name, wanted_by in sorted(set(unresolved)):
            holder = siblings.get(name)
            where = (f"provided by nothing in the set; {holder} declares it and is pinned in "
                     f"scripts/corpus-siblings.lock") if holder else \
                    "provided by nothing in the set, and no pinned sibling declares it"
            print(f"  {name}, wanted by {wanted_by}, {where}")
        return 1

    print(f"every DT_NEEDED edge resolves: {sum(len(n) for _, n, _ in details)} edges, none unresolved")
    return 0


if __name__ == "__main__":
    sys.exit(main())
