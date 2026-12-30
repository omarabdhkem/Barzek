#!/usr/bin/env python3
"""Fetch one row of `scripts/programs.lock`, verify it, and unpack it.

    fetch-program.py <name> <directory> [--lock PATH]

Downloads the package the row names, checks its size and SHA-256 against the
lock, unpacks it, and - for a program - checks the extracted binary's own
SHA-256 too. The archive format is read from the URL: a Debian `.deb` is an `ar`
archive holding a tarball, an Alpine `.apk` is a gzipped tar. A package checksum says nothing about the file inside it, so both
are checked and neither is inferred from the other.

Nothing here consults an index, a mirror or a "latest": the row is the pin, and
a mismatch is a refusal rather than a warning. That is the whole point - a
download that quietly succeeds with different bytes is the failure this exists
to prevent.
"""

import hashlib
import io
import lzma
import os
import sys
import tarfile
import urllib.request

LOCK = os.path.join(os.path.dirname(os.path.abspath(__file__)), "programs.lock")


def rows(path):
    for line in open(path):
        line = line.rstrip("\n")
        if not line or line.startswith("#"):
            continue
        kind, package, version, url, size, sha, member, binary_sha = line.split("\t")
        yield {
            "kind": kind, "package": package, "version": version, "url": url,
            "size": int(size), "sha256": sha, "member": member,
            "binary_sha256": binary_sha,
        }


def digest(data):
    return hashlib.sha256(data).hexdigest()


def unpack(data, directory, url):
    """Extract a package into `directory`, in the format its URL names."""
    if url.endswith(".apk"):
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
            archive.extractall(directory, filter="data")
        return
    stream = io.BytesIO(data)
    assert stream.read(8) == b"!<arch>\n", "not an ar archive"
    payload = None
    while True:
        header = stream.read(60)
        if len(header) < 60:
            break
        name = header[:16].decode().strip().rstrip("/")
        size = int(header[48:58].decode().strip())
        body = stream.read(size)
        if size % 2:
            stream.read(1)
        if name.startswith("data.tar"):
            payload = body
    if payload is None:
        raise SystemExit("the .deb has no data.tar member")
    if payload[:6] == b"\xfd7zXZ\x00":
        payload = lzma.decompress(payload)
    with tarfile.open(fileobj=io.BytesIO(payload)) as archive:
        archive.extractall(directory, filter="data")


def main(argv):
    if len(argv) < 3:
        raise SystemExit(__doc__.strip())
    wanted, directory = argv[1], argv[2]
    lock = argv[4] if len(argv) > 3 and argv[3] == "--lock" else LOCK
    row = next((row for row in rows(lock) if row["package"] == wanted), None)
    if row is None:
        raise SystemExit(f"no row for {wanted!r} in {lock}")

    with urllib.request.urlopen(row["url"], timeout=120) as response:
        data = response.read()
    if len(data) != row["size"]:
        raise SystemExit(
            f"{wanted}: {len(data)} bytes, the lock says {row['size']} - refusing"
        )
    if digest(data) != row["sha256"]:
        raise SystemExit(f"{wanted}: sha256 differs from the lock - refusing")

    os.makedirs(directory, exist_ok=True)
    unpack(data, directory, row["url"])
    print(f"{wanted} {row['version']}: package {row['size']} bytes, sha256 matches")

    if row["kind"] == "program" and row["member"] != "-":
        path = os.path.join(directory, row["member"].lstrip("./"))
        binary = open(path, "rb").read()
        if digest(binary) != row["binary_sha256"]:
            raise SystemExit(f"{wanted}: the binary inside differs from the lock - refusing")
        print(f"  {row['member']}: {len(binary)} bytes, sha256 matches")


if __name__ == "__main__":
    main(sys.argv)
