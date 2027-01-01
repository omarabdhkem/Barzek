#!/usr/bin/env python3
"""Run one function of the pinned corpus under qemu and print what it answered.

The other half of the run-share harness: the engine enters a function and
digests what came back, this runs the same bytes under `qemu-aarch64-static`
with the same input set and prints the same digest, so the two can be compared
without either side trusting the other.

No aarch64 toolchain is needed. The driver is hand-encoded and the ELF is
written here - a single R|W|X PT_LOAD holding the function's body at its own
address (shifted by a page-aligned amount, because the host's first pages are
not mappable), the driver, the input pattern and a slot for `x0`. The driver
mmaps the harness's fixed input regions at their addresses (anonymous, so zeroed),
sets `x0..x7` to the harness's fixed input set, calls the function through a
register, then writes `x0` and the region to stdout as raw bytes.

Usage:
    run-share-oracle.py <manifest> <address> <depth>
prints one line: `returned <digest>` or `no-answer <reason>`.
"""


import ctypes, os, shutil, struct, sys, subprocess, tempfile

INPUT_BASE = 0x40_0000_0000
INPUT_SIZE = 4096
# Set 3: one region per pointer argument, 64 KiB apart and zeroed, mirroring the
# harness. Set 2 put every pointer into one region, which made a read past one
# object a read of the next one.
INPUT_REGIONS = 5
INPUT_STRIDE = 0x1_0000
# Where the code is placed. Not 0x1000: qemu maps the guest image at the guest
# address it names, and the host's first page is not mappable ("Error mapping
# file: Operation not permitted"). Everything shifts together by a page-aligned
# amount, so PC-relative addressing, adrp pages and `bl` displacements all mean
# what they meant in the object.
SEGMENT_BASE = 0x4000_0000
STACK_BASE = 0x30_0000
STACK_SIZE = 0x1_0000

def movz(rd, imm16, shift=0):
    return 0xd2800000 | ((shift // 16) << 21) | ((imm16 & 0xffff) << 5) | rd

def movk(rd, imm16, shift=0):
    return 0xf2800000 | ((shift // 16) << 21) | ((imm16 & 0xffff) << 5) | rd

def mov_imm(rd, value):
    value &= (1 << 64) - 1
    out = [movz(rd, value & 0xffff)]
    for shift in (16, 32, 48):
        part = (value >> shift) & 0xffff
        if part:
            out.append(movk(rd, part, shift))
    return out

SVC = 0xd4000001
def blr(rn): return 0xd63f0000 | (rn << 5)
def ldrb_post(rt, rn): return 0x38401400 | (rn << 5) | rt
def strb_post(rt, rn): return 0x38001400 | (rn << 5) | rt
def subs_imm1(rd, rn): return 0xf1000400 | (rn << 5) | rd
def b_ne(offset_words): return 0x54000000 | ((offset_words & 0x7ffff) << 5) | 0x1
def str_x(rt, rn, off): return 0xf9000000 | ((off // 8) << 10) | (rn << 5) | rt
RET = 0xd65f03c0

def build(bodies, entry):
    """bodies: list of (address, bytes). entry: the function's address."""
    shift = SEGMENT_BASE - 0x1000
    highest = max(addr + len(code) for addr, code in bodies)
    driver_addr = (highest + 0xfff) & ~0xfff
    code = []
    # mmap the input regions at their fixed addresses. Anonymous memory arrives
    # zeroed, which is what set 3 asks for: the byte after any object is the end
    # of a mapping rather than another object.
    for region in range(INPUT_REGIONS):
        code += mov_imm(0, INPUT_BASE + region * INPUT_STRIDE)
        code += mov_imm(1, INPUT_SIZE)
        code += mov_imm(2, 3)              # PROT_READ | PROT_WRITE
        code += mov_imm(3, 0x32)           # MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED
        code += mov_imm(4, (1 << 64) - 1)  # fd = -1
        code += mov_imm(5, 0)
        code += mov_imm(8, 222)            # mmap
        code.append(SVC)
    # mmap a stack, because a body that saves anything needs one.
    code += mov_imm(0, STACK_BASE)
    code += mov_imm(1, STACK_SIZE)
    code += mov_imm(2, 3)
    code += mov_imm(3, 0x32)
    code += mov_imm(4, (1 << 64) - 1)
    code += mov_imm(5, 0)
    code += mov_imm(8, 222)
    code.append(SVC)
    code += mov_imm(9, STACK_BASE + STACK_SIZE - 16)
    code.append(0x91000000 | (9 << 5) | 31)   # mov sp, x9  (add sp, x9, #0)
    # the fixed input set, with any register the caller overrides.
    # Set 3, mirroring the harness: each pointer argument in its own zeroed
    # region, 64 KiB apart, with the two size arguments still sizes.
    fixed = {
        0: INPUT_BASE + 0x100,
        1: INPUT_BASE + INPUT_STRIDE + 0x100,
        2: 0x40,
        3: INPUT_BASE + INPUT_STRIDE * 2 + 0x100,
        4: 0x10,
        5: INPUT_BASE + INPUT_STRIDE * 3 + 0x100,
        6: 1,
        7: INPUT_BASE + INPUT_STRIDE * 4 + 0x100,
    }
    for register in range(8):
        code += mov_imm(register, OVERRIDES.get(register, fixed.get(register, 0)))
    # call the function through a register, as a guest would.
    code += mov_imm(9, entry + shift)
    code.append(blr(9))
    # store x0, then write x0 and the region to stdout.
    code += mov_imm(10, driver_addr + shift + 0x800)
    code.append(str_x(0, 10, 0))
    code += mov_imm(0, 1)
    code += mov_imm(1, driver_addr + shift + 0x800)
    code += mov_imm(2, 8)
    code += mov_imm(8, 64)
    code.append(SVC)
    code += mov_imm(0, 1)
    code += mov_imm(1, INPUT_BASE)
    code += mov_imm(2, INPUT_SIZE)
    code += mov_imm(8, 64)
    code.append(SVC)
    code += mov_imm(0, 0)
    code += mov_imm(8, 93)
    code.append(SVC)

    driver = b"".join(struct.pack("<I", word) for word in code)

    segment = bytearray(driver_addr + 0x2000 - 0x1000)
    for address, body in bodies:
        start = address + shift - SEGMENT_BASE
        segment[start:start + len(body)] = body
    start = driver_addr + shift - SEGMENT_BASE
    segment[start:start + len(driver)] = driver

    # ELF64 header, one PT_LOAD, no sections.
    entry_point = driver_addr + shift
    ident = b"\x7fELF" + bytes([2, 1, 1, 0]) + b"\x00" * 8
    header = ident + struct.pack("<HHIQQQIHHHHHH",
                                 2, 0xb7, 1, entry_point, 64, 0, 0, 64, 56, 1, 0, 0, 0)
    # The segment starts at file offset 0x1000, not 0: at offset 0 sit the
    # headers, and a segment mapped from 0 would put the ELF magic at the entry
    # point (which qemu duly executed as an illegal instruction).
    phdr = struct.pack("<IIQQQQQQ", 1, 7, 0x1000, SEGMENT_BASE, SEGMENT_BASE,
                       len(segment), len(segment), 0x1000)
    padding = b"\x00" * (0x1000 - len(header) - len(phdr))
    return header + phdr + padding + bytes(segment)

QEMU = os.environ.get("QEMU_AARCH64", "qemu-aarch64-static")
# A second qemu build, used only to answer one question: does this build die where
# the first one does? Everything else about the run is held constant - the same
# image, the same flags, this same script - because a comparison that changes two
# things answers a question nobody asked. When it is unset the oracle behaves
# exactly as before.
QEMU_ALT = os.environ.get("QEMU_ALT")

# `personality(ADDR_NO_RANDOMIZE)`: the guest runs with the host's address-space
# randomization off.
#
# The placement of the guest's stack and mappings decides whether some functions
# find a pointer they can use, and that made the reference nondeterministic: two
# functions per corpus run died 10 of 10 times inside the run, a different pair
# each run, and none died with the flag set. Five runs on the same tree, same
# command, the only difference being the flag:
#
#   randomization on   matched 1620  differed 20  not compared 2  faulted 7641
#   randomization on   matched 1620  differed 20  not compared 2  faulted 7641
#   randomization off  matched 1622  differed 20  not compared 0  faulted 7641
#   randomization off  matched 1622  differed 20  not compared 0  faulted 7641
#
# The two functions that were unanswered came back as matched, and nothing else
# moved. A reference that is reproducible only most of the time cannot be a
# baseline: the acceptance set the corpus reports has to be the same set twice,
# or a lockfile over it records noise instead of change.
ADDR_NO_RANDOMIZE = 0x0040000


def _disable_address_randomization():
    """Run in the child, between fork and exec, and in no other process.

    Setting it here rather than in this script's own process is the point: the
    oracle's temp files, its own heap and anything it later spawns keep whatever
    the caller gave them, and only the guest is pinned.
    """
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.personality(ADDR_NO_RANDOMIZE) == -1:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))


def run_qemu(command, **kwargs):
    """Run one qemu child with randomization off, and refuse if it cannot be set.

    A fallback would be worse than a failure here: the run would go on with
    randomization on and nothing in the output would say the reference had
    changed character, which is exactly the silent difference this fixes.
    """
    try:
        return subprocess.run(
            command, preexec_fn=_disable_address_randomization, **kwargs)
    except (OSError, subprocess.SubprocessError) as error:
        print(
            "run-share-oracle: FAILED: personality(ADDR_NO_RANDOMIZE) did not "
            "take: %s. Refusing to measure, because a reference with "
            "randomization on is the nondeterminism this script removes."
            % error,
            file=sys.stderr,
        )
        raise SystemExit(2)
# Argument registers the caller overrides, for localizing a disagreement.
OVERRIDES = {}

def digest(region):
    """FNV-1a over the region alone, as the harness computes it."""
    hash = 0xcbf29ce484222325
    for byte in region:
        hash ^= byte
        hash = (hash * 0x100000001b3) & ((1 << 64) - 1)
    return hash


def main(argv):
    if len(argv) < 4:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    manifest_path, address, depth = argv[1], int(argv[2], 16), int(argv[3])
    global OVERRIDES
    for argument in argv[4:]:
        name, value = argument.split("=")
        OVERRIDES[int(name[1:])] = int(value, 0)
    image_path = None
    for line in open(manifest_path):
        if line.startswith("image\t"):
            image_path = line.rstrip("\n").split("\t")[1]
    if image_path is None:
        print("no-answer the manifest names no image")
        return 0
    image = open(image_path, "rb").read()
    rows = []
    for line in open(manifest_path):
        f = line.rstrip("\n").split("\t")
        if f[0] == "function":
            rows.append((f[1], int(f[2], 16), int(f[3], 16), int(f[4], 16)))
    by_address = {row[1]: row for row in rows}
    if address not in by_address:
        print("no-answer the manifest names no function at that address")
        return 0
    bodies = []
    entry_row = by_address[address]
    bodies.append((entry_row[1], image[entry_row[2]:entry_row[2] + entry_row[3]]))
    # callees to `depth`, by direct bl, same rule as the harness
    frontier = [(entry_row[1], image[entry_row[2]:entry_row[2] + entry_row[3]])]
    seen = {entry_row[1]}
    for _ in range(depth):
        nxt = []
        for addr, code in frontier:
            for i in range(0, len(code) - 3, 4):
                word = struct.unpack_from("<I", code, i)[0]
                if (word >> 26) == 0x25:
                    imm = word & 0x3ffffff
                    if imm & 0x2000000:
                        imm -= 0x4000000
                    target = addr + i + imm * 4
                    if target in by_address and target not in seen:
                        seen.add(target)
                        row = by_address[target]
                        body = image[row[2]:row[2] + row[3]]
                        bodies.append((target, body))
                        nxt.append((target, body))
        frontier = nxt
    with tempfile.TemporaryDirectory() as directory:
        out = os.path.join(directory, "function.elf")
        with open(out, "wb") as handle:
            handle.write(build(bodies, address))
        os.chmod(out, 0o755)
        try:
            run = run_qemu([QEMU, out], capture_output=True, timeout=120)
        except subprocess.TimeoutExpired:
            print("no-answer qemu did not finish in 120s")
            return 0
    if run.returncode != 0 or len(run.stdout) < 8:
        reason = run.stderr.decode("utf-8", "replace").strip().splitlines()
        if run.returncode < 0:
            # A guest fault kills qemu-user itself and it exits with the signal
            # and no message, so the answer said only "qemu exited -11" and the
            # address was lost. Re-run once with qemu's own guest-error log: the
            # second run costs a second and turns a signal number into the place
            # the guest faulted, which is what decides whether the engine should
            # have faulted there too.
            # -strace as well as the guest-error log: the guest here is a driver
            # that mmaps, calls and writes its answer, so the tail of the syscall
            # trace says how far it got - whether the death is in the driver's
            # setup, at the call, or inside the guest function. That distinguishes
            # the two candidates without needing a fault address, which neither
            # build supplies.
            detail = run_qemu(
                [QEMU, "-strace", "-d", "guest_errors", out],
                capture_output=True, timeout=120)
            err_lines = [line.strip() for line in
                         detail.stderr.decode("utf-8", "replace").splitlines() if line.strip()]
            out_lines = [line.strip() for line in
                         detail.stdout.decode("utf-8", "replace").splitlines() if line.strip()]
            # How often it dies, not only that it did. The exclusion set moves
            # between runs, and a function that dies once in three is a different
            # finding from one that dies every time: the first is a nondeterministic
            # path, the second is a property of the function under this oracle.
            # Ten runs, not three. Three cannot separate a function that always
            # dies from one with a 20% death rate: after a death, three tries give
            # zero further deaths about half the time for such a function (0.8^3),
            # so "died 1 of 3" and "died 3 of 3" are both ordinary. Ten brings that
            # to about one run in nine, which is enough to say "dies every time"
            # about the stable core and to leave a flickering function as a count.
            repeats = 0
            for _ in range(9):
                again = run_qemu([QEMU, out], capture_output=True, timeout=120)
                if again.returncode != 0 or len(again.stdout) < 8:
                    repeats += 1
            signal_line = "qemu died on signal %d, and %d of 10 runs of the same image died" % (
                -run.returncode, 1 + repeats)
            # Both streams, counted before they are read: an empty trace is only
            # meaningful if it is known which stream was empty, and qemu has
            # changed where it writes this between builds.
            signal_line += " (strace: %d stderr lines, %d stdout lines)" % (
                len(err_lines), len(out_lines))
            if err_lines:
                signal_line += ": last " + " | ".join(err_lines[-4:])[:400]
            elif out_lines:
                signal_line += ": stdout last " + " | ".join(out_lines[-4:])[:400]
            # An empty guest trace is ambiguous on its own - either the guest made
            # no syscall or qemu died before it could print one - so the host side
            # is traced too. The pair separates the three states that matter: the
            # guest reached the call and died in it, the guest died before the
            # call, or qemu died in its own setup before the guest ran at all.
            host_strace = shutil.which("strace")
            if not host_strace:
                # Said out loud rather than skipped: an absent tool and an empty
                # trace look identical in a report that only prints the trace.
                signal_line += "; no host strace on this runner"
            if host_strace:
                trace_path = os.path.join(directory, "host.trace")
                traced = run_qemu(
                    [host_strace, "-f", "-o", trace_path, QEMU, out],
                    capture_output=True, timeout=120)
                if traced.returncode != 0:
                    # strace itself failing is not the same as a trace with nothing
                    # in it: a refused ptrace under a seccomp profile looks exactly
                    # like a silent crash if only the trace file is read.
                    first = [line.strip() for line in
                             traced.stderr.decode("utf-8", "replace").splitlines()
                             if line.strip()][:1]
                    signal_line += "; host strace failed (return %d)%s" % (
                        traced.returncode,
                        ": " + first[0][:120] if first else "")
                try:
                    with open(trace_path, encoding="utf-8", errors="replace") as handle:
                        host_lines = [line.strip() for line in handle if line.strip()]
                except OSError:
                    host_lines = []
                if host_lines:
                    signal_line += "; host: " + " | ".join(host_lines[-3:])[:400]
            if QEMU_ALT:
                # The same image, the same flags, a different build. A death here
                # is a death under both builds and means the image is the suspect;
                # an answer here means the first build is.
                alt = run_qemu([QEMU_ALT, out], capture_output=True, timeout=120)
                if alt.returncode == 0 and len(alt.stdout) >= 8:
                    returned = struct.unpack("<Q", alt.stdout[:8])[0]
                    region = alt.stdout[8:8 + INPUT_SIZE]
                    signal_line += "; the second build answered x0=%#x region=%#x" % (
                        returned, digest(region))
                else:
                    # The second build fails differently from the first - it has a
                    # guest-fault path that prints and exits instead of dying - so
                    # its own first line is the only place the fault is named.
                    alt_lines = [line.strip() for line in
                                 alt.stderr.decode("utf-8", "replace").splitlines()
                                 if line.strip()]
                    # More than the first line: a guest fault is reported as an
                    # address, an access and an access type, and "invalid read at
                    # 0x0" is a different datum from "invalid write of size 8 at
                    # 0x...". Four lines, capped, keeps the reason readable.
                    detail = (" | ".join(alt_lines[:4])[:400]
                              if alt_lines else "and said nothing")
                    signal_line += "; the second build died too (return %d): %s" % (
                        alt.returncode, detail)
            print("no-answer %s" % signal_line)
            return 0
        print("no-answer %s" % (reason[0] if reason else "qemu exited %d" % run.returncode))
        return 0
    returned = struct.unpack("<Q", run.stdout[:8])[0]
    region = run.stdout[8:8 + INPUT_SIZE]
    print("returned x0=%#x region=%#x bytes=%s" % (returned, digest(region), region.hex()))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
