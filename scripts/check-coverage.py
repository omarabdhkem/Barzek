#!/usr/bin/env python3
"""Fail when decoder coverage over the committed fixture drops below the baseline.

The measurement itself lives in crates/translation-core/examples/coverage.rs; this
script runs it on the committed fixture binary, reads the machine-readable
COVERAGE line it prints, and compares the decoded count with
scripts/coverage-baseline.txt.
"""

import argparse
import hashlib
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
FIXTURE = ROOT / "crates/translation-core/tests/fixtures/coverage/coverage_fixture.aarch64.so"
BASELINE = ROOT / "scripts/coverage-baseline.txt"


def read_baseline(path):
    values = {}
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        key, _, value = line.partition("=")
        values[key.strip()] = value.strip()
    return values


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--baseline", default=str(BASELINE),
                        help="the baseline to compare against; the committed one by default")
    parser.add_argument("--fixture", default=str(FIXTURE),
                        help="the fixture binary to measure; the committed one by default")
    args = parser.parse_args()
    baseline_path = pathlib.Path(args.baseline)
    fixture = pathlib.Path(args.fixture)
    baseline = read_baseline(baseline_path)
    run = subprocess.run(
        [
            "cargo", "run", "-q", "-p", "translation-core", "--example", "coverage",
            "--", str(fixture), "--all",
        ],
        cwd=ROOT, capture_output=True, text=True,
    )
    if run.returncode != 0:
        print(run.stdout, end="")
        print(run.stderr, end="", file=sys.stderr)
        return 1
    line = next((l for l in run.stdout.splitlines() if l.startswith("COVERAGE ")), None)
    if line is None:
        print("no COVERAGE line in the coverage example output", file=sys.stderr)
        return 1
    fields = dict(item.split("=", 1) for item in line.split()[1:])
    decoded = int(fields["decoded"])
    total = int(fields["total"])
    excluded = int(fields["excluded"])
    baseline_decoded = int(baseline["decoded"])
    baseline_total = int(baseline["total"])
    digest = hashlib.sha256(fixture.read_bytes()).hexdigest()
    percent = decoded * 100.0 / total if total else 0.0
    print(
        f"coverage: decoded {decoded} of {total} words, {percent:.1f}%, "
        f"baseline {baseline_decoded} of {baseline_total} - "
        f"counted: every 4-byte word in the executable sections of "
        f"{fixture.name} (sha256 {digest[:16]}...); "
        f"excluded: {excluded} all-zero words, which are padding rather than instructions; "
        f"denominator: the {total} words in those sections"
    )
    if digest != baseline["sha256"]:
        print(
            "fixture changed: the committed binary no longer matches the baseline hash, "
            "so this is a different measurement",
            file=sys.stderr,
        )
        return 1
    if total != baseline_total:
        print(
            f"denominator changed: {total} words, baseline {baseline_total}",
            file=sys.stderr,
        )
        return 1
    if decoded < baseline_decoded:
        print(
            f"coverage dropped: decoded {decoded} of {total}, baseline {baseline_decoded}",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
