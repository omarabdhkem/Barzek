//! Measure how much real, compiler-produced AArch64 the translator lowers, and
//! rank what to build next by how many functions each missing feature unlocks.
//!
//! Two ways in:
//!
//! ```text
//! # one library that the runtime loader accepts
//! cargo run --release -p proxy-bridge --example real_coverage -- libc.so.6 names.txt
//!
//! # a corpus manifest produced by scripts/blocker-report.py, which does not
//! # need the loader and so works on libraries that carry TLS relocations
//! cargo run --release -p proxy-bridge --example real_coverage -- \
//!     --manifest /tmp/corpus/libc.manifest --json-out /tmp/report.json
//! ```
//!
//! What it reports:
//!
//! * the unit: each function is offered to the translator twice, as a body of
//!   its own and as a unit with the function at every direct `bl` target inside
//!   the same library, one level deep. A function counts as lowered when either
//!   is accepted,
//! * function share: functions the translator lowers end to end,
//! * instruction share: distinct instruction words it lowers, weighted by how
//!   often they appear,
//! * for every blocked function, the *set* of causes, collected by decoding
//!   every word rather than stopping at the first one. A cause that is the only
//!   one blocking a function is a *sole cause* and fixing it lowers that
//!   function immediately; a cause that merely appears in the set may be behind
//!   other blockers in the same function,
//! * a greedy order over the causes: fix the one that unlocks the most, assume
//!   it is fixed, repeat.
//!
//! The translator stays the only judge of whether a function lowers. The
//! per-word scan only explains *why* it did not, and any function where the two
//! disagree is reported instead of being quietly resolved.
//!
//! The five-library corpus is pinned in `scripts/corpus.lock`, which the script
//! verifies every download against. The single-library corpus this was first run
//! against, so the historical numbers can be reproduced:
//!
//! * Debian trixie `libc6_2.41-12+deb13u6_arm64.deb` from
//!   `deb.debian.org/debian/pool/main/g/glibc/`, extracted with `dpkg-deb -x`;
//! * the function list is `readelf -sW <libc.so.6>` filtered to
//!   `$4 == "FUNC" && $3 > 0 && $7 != "UND"`, names stripped at `@`, sorted and
//!   deduplicated with `sort -u`.
//!
//! Nothing here changes the engine; it only asks it questions.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use proxy_bridge::elf::LoadedLibrary;
use proxy_bridge::report::{BlockedFunction, json_array};
use translation_core::arm64::{self, Arm64Instruction, SystemRegister};
use translation_core::{
    TranslationBackend, TranslationError, TranslationRequest, TranslationRuntime, TranslationUnit,
    TranslatorBackend, UnitBody,
};

/// `RET`, used as the second word of a one-instruction body.
const RET: u32 = 0xd65f_03c0;

/// A word the decoder still refuses, named by family and form: `sxtw x2, w20`.
///
/// It stands where `svc #0` stood in the synthetic fixtures until #221 decoded
/// `svc`, so the cause machinery keeps a sole cause to exercise.
const CAUSE_BITFIELD: &str = "decoder refuses: data processing immediate / bitfield";
const CAUSE_INDIRECT: &str = "indirect branch or call (BR/BLR)";
const CAUSE_THREAD_POINTER: &str = "thread pointer access (MRS TPIDR_EL0)";
const CAUSE_REGISTER: &str = "refused register outside the supported subset";
const CAUSE_CALL_OUTSIDE: &str = "direct call (BL) to a target with no body in the unit";
const CAUSE_BRANCH_OUTSIDE: &str = "direct branch (B/B.cond/CBZ/TBZ) outside the unit";

/// What one measurement covers, printed with every run so a number always
/// carries the unit it was measured in.
const UNIT_DESCRIPTION: &str = "each function is offered to the translator twice: as a body of its own, and as a unit with \
     the function at every direct `bl` target that is a function in the same library, one level \
     deep. A function counts as lowered when either offer is accepted. A refusal is explained \
     from the function's own code and from the callees' code the unit included.";

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|argument| argument == "--self-test") {
        self_test();
        return;
    }
    let mut manifests: Vec<&String> = Vec::new();
    for (index, argument) in arguments.iter().enumerate() {
        if argument == "--manifest"
            && let Some(value) = arguments.get(index + 1)
        {
            manifests.push(value);
        }
    }
    let json_out = flag_value(&arguments, "--json-out").map(PathBuf::from);
    // The two instruments at one head: the unit offering the example has always
    // used, and the code map. Which one produced a number is stated with it.
    let map_path = arguments.iter().any(|argument| argument == "--map");
    // The isolation control: the map path with the derived slots left out, so a
    // number can be attributed to the slots rather than to the map.
    let slots_in_map = !arguments.iter().any(|argument| argument == "--no-slots");
    let reduce_out = flag_value(&arguments, "--reduce").map(PathBuf::from);
    // Where to append the x86_64 bytes of every function this run lowers, so
    // the emitted instruction stream can be counted from the output itself.
    let dump_path = flag_value(&arguments, "--dump").map(PathBuf::from);
    // Emit one shared epilogue per block instead of one copy per exit path.
    // Which shape produced a number is stated with it.
    let options = translation_core::Options {
        shared_epilogue: arguments
            .iter()
            .any(|argument| argument == "--shared-epilogue"),
        ..translation_core::Options::default()
    };
    let mut reduced_inputs: Vec<&str> = Vec::new();
    for (index, argument) in arguments.iter().enumerate() {
        if argument == "--reduced"
            && let Some(value) = arguments.get(index + 1)
        {
            reduced_inputs.push(value);
        }
    }
    let top = flag_value(&arguments, "--top")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(10);

    // The positional form names a shared object and a name list, so a value
    // without a flag in front of it is what that form means. The guard belongs
    // to the forms whose every argument is a flag.
    if !(manifests.is_empty() && reduced_inputs.is_empty()) {
        reject_unconsumed(
            &arguments,
            &[
                "--manifest",
                "--json-out",
                "--top",
                "--reduce",
                "--reduced",
                "--dump",
            ],
            &["--map", "--no-slots", "--shared-epilogue"],
        );
    }

    if !reduced_inputs.is_empty() {
        let merged = merge_reduced(&reduced_inputs);
        let report = report_from(&merged, top);
        print_report(&report, top);
        if let Some(path) = json_out {
            write_json(&report, &path);
        }
        report_peak("report");
        return;
    }

    if manifests.is_empty() {
        // Legacy form: a shared object the loader accepts, plus a name list.
        let positional: Vec<&String> = arguments
            .iter()
            .filter(|argument| !argument.starts_with("--"))
            .collect();
        if positional.len() < 2 {
            eprintln!(
                "usage: real_coverage <shared-object> <function-names-file>\n       \
                 real_coverage --manifest <manifest> [--manifest <manifest>]... \
                 [--json-out <path>] [--top <n>]\n       \
                 real_coverage --self-test"
            );
            std::process::exit(2);
        }
        let image = match load_through_loader(Path::new(positional[0]), Path::new(positional[1])) {
            Ok(image) => image,
            Err(error) => {
                eprintln!("cannot load {}: {error}", positional[0]);
                eprintln!(
                    "the runtime loader applies every relocation or refuses the image; for \
                     libraries it refuses, build a manifest with scripts/blocker-report.py"
                );
                std::process::exit(1);
            }
        };
        let report = analyse(&[image], top, map_path, true, dump_path.as_deref(), options);
        print_report(&report, top);
        if let Some(path) = json_out {
            write_json(&report, &path);
        }
        report_peak("report");
        return;
    }

    let mut libraries = Vec::new();
    for manifest in manifests {
        match read_manifest(Path::new(manifest)) {
            Ok(image) => libraries.push(image),
            Err(error) => {
                eprintln!("cannot read manifest {manifest}: {error}");
                std::process::exit(1);
            }
        }
    }
    if let Some(path) = reduce_out {
        if json_out.is_some() {
            eprintln!("--reduce writes the reduction, not a report; drop --json-out");
            std::process::exit(2);
        }
        let reduced = reduce(
            &libraries,
            map_path,
            slots_in_map,
            dump_path.as_deref(),
            options,
        );
        write_reduced(&reduced, &path);
        eprintln!(
            "reduced {} librar{} to {}",
            libraries.len(),
            if libraries.len() == 1 { "y" } else { "ies" },
            path.display()
        );
        report_peak("reduce");
        return;
    }
    let report = analyse(
        &libraries,
        top,
        map_path,
        slots_in_map,
        dump_path.as_deref(),
        options,
    );
    print_report(&report, top);
    if let Some(path) = json_out {
        write_json(&report, &path);
    }
    report_peak("report");
}

/// Write the reduced form: tallies, causes, per-function blocker sets and the
/// distinct-word histogram. No library bytes and no bodies, which is the point.
fn write_reduced(reduced: &Reduced, path: &Path) {
    let mut out = String::new();
    for tally in &reduced.tallies {
        out.push_str(&format!(
            "library\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            tally.name,
            tally.package,
            tally.deb_sha256,
            tally.functions,
            tally.lowered,
            tally.words,
            tally.words_in_lowered
        ));
    }
    for (cause, stat) in &reduced.causes {
        out.push_str(&format!(
            "cause\t{cause}\t{}\t{}\t{}\n",
            stat.sole, stat.affected, stat.example
        ));
    }
    for record in &reduced.blocked_functions {
        out.push_str(&format!(
            "blocked\t{}\t{}\t{}\t{}\t",
            record.causes().len(),
            record.library(),
            record.symbol(),
            record.offset()
        ));
        let mut first = true;
        for cause in record.causes() {
            if !first {
                out.push('\t');
            }
            first = false;
            out.push_str(cause);
        }
        out.push('\n');
    }
    for (word, count) in &reduced.word_counts {
        out.push_str(&format!("word\t{word:08x}\t{count}\n"));
    }
    for line in &reduced.disagreements {
        out.push_str(&format!("disagreement\t{line}\n"));
    }
    for line in &reduced.skipped {
        out.push_str(&format!("skipped\t{line}\n"));
    }
    if let Err(error) = std::fs::write(path, out) {
        eprintln!("cannot write {}: {error}", path.display());
        std::process::exit(1);
    }
}

fn merge_reduced(paths: &[&str]) -> Reduced {
    let mut merged = Reduced {
        tallies: Vec::new(),
        causes: BTreeMap::new(),
        blocked_functions: Vec::new(),
        unattributed: Vec::new(),
        word_counts: BTreeMap::new(),
        disagreements: Vec::new(),
        skipped: Vec::new(),
    };
    for path in paths {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("cannot read {path}: {error}");
                std::process::exit(1);
            }
        };
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.as_slice() {
                [
                    "library",
                    name,
                    package,
                    sha,
                    functions,
                    lowered,
                    words,
                    words_lowered,
                ] => merged.tallies.push(LibraryTally {
                    name: (*name).to_owned(),
                    package: (*package).to_owned(),
                    deb_sha256: (*sha).to_owned(),
                    functions: functions.parse().unwrap_or(0),
                    lowered: lowered.parse().unwrap_or(0),
                    words: words.parse().unwrap_or(0),
                    words_in_lowered: words_lowered.parse().unwrap_or(0),
                }),
                ["cause", cause, sole, affected, example] => {
                    let entry = merged
                        .causes
                        .entry((*cause).to_owned())
                        .or_insert(CauseStat {
                            sole: 0,
                            affected: 0,
                            example: (*example).to_owned(),
                        });
                    entry.sole += sole.parse::<usize>().unwrap_or(0);
                    entry.affected += affected.parse::<usize>().unwrap_or(0);
                    // Same total order as the single-pass path, so the merged report
                    // does not depend on the order the reduced files are read in.
                    if !example.is_empty()
                        && (entry.example.is_empty() || example < &entry.example.as_str())
                    {
                        entry.example = (*example).to_owned();
                    }
                }
                ["blocked", count, library, symbol, offset, rest @ ..] => {
                    let expected = count.parse::<usize>().unwrap_or(rest.len());
                    if rest.len() == expected {
                        let causes: BTreeSet<String> =
                            rest.iter().map(|cause| (*cause).to_owned()).collect();
                        match BlockedFunction::new(
                            *library,
                            *symbol,
                            offset.parse::<u64>().unwrap_or(0),
                            causes,
                        ) {
                            Ok(record) => merged.blocked_functions.push(record),
                            Err(error) => merged.disagreements.push(format!(
                                "{library}:{symbol} is blocked but cannot be recorded: {error}"
                            )),
                        }
                    }
                }
                ["word", word, count] => {
                    if let (Ok(word), Ok(count)) =
                        (u32::from_str_radix(word, 16), count.parse::<usize>())
                    {
                        *merged.word_counts.entry(word).or_default() += count;
                    }
                }
                ["disagreement", line] => merged.disagreements.push((*line).to_owned()),
                ["skipped", line] => merged.skipped.push((*line).to_owned()),
                _ => {}
            }
        }
    }
    merged
}

/// This process's peak resident set, from the kernel, so a run reports the
/// memory it actually used rather than relying on an external measurement.
fn peak_resident_mib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(value) = line.strip_prefix("VmHWM:") {
            let kilobytes: u64 = value.split_whitespace().next()?.parse().ok()?;
            return Some(kilobytes / 1024);
        }
    }
    None
}

fn report_peak(label: &str) {
    match peak_resident_mib() {
        Some(mib) => eprintln!("{label}: peak resident {mib} MiB"),
        None => eprintln!("{label}: peak resident unavailable on this platform"),
    }
}

/// Refuse an argument the run did not consume.
///
/// `--reduced a b c` with one flag reads only `a` and prints a valid-looking
/// single-library report, which is a wrong number obtained quietly. Every flag
/// must be followed by exactly the values it consumes, and anything else is an
/// error that names the argument it did not consume.
fn reject_unconsumed(arguments: &[String], single_valued: &[&str], booleans: &[&str]) {
    let mut index = 0;
    while index < arguments.len() {
        let argument = &arguments[index];
        if !argument.starts_with("--") {
            eprintln!("did not consume {argument:?}: a value without a flag before it");
            std::process::exit(2);
        }
        // A flag that takes no value consumes one argument, not two.
        if booleans.contains(&argument.as_str()) {
            index += 1;
            continue;
        }
        if !single_valued.contains(&argument.as_str()) {
            eprintln!("did not consume {argument:?}: unknown flag");
            std::process::exit(2);
        }
        index += 2;
    }
}

fn flag_value<'a>(arguments: &'a [String], flag: &str) -> Option<&'a str> {
    arguments
        .iter()
        .position(|argument| argument == flag)
        .and_then(|index| arguments.get(index + 1))
        .map(String::as_str)
}

// ---------------------------------------------------------------------------
// Corpus input
// ---------------------------------------------------------------------------

/// One function to analyse, with the byte range it occupies in the image file.
struct FunctionRow {
    name: String,
    address: u64,
    offset: usize,
    size: usize,
}

/// One shared object and the functions selected from it.
struct LibraryImage {
    name: String,
    package: String,
    deb_sha256: String,
    bytes: Vec<u8>,
    functions: Vec<FunctionRow>,
    /// The GOT slots the relocation tables name, and what they hold.
    ///
    /// These are a model of what the runtime loader would write, derived from
    /// the image's relocation tables, not a run of the loader: the corpus
    /// libraries do not load (they carry `TLS_TPREL64`, which is M5's), so
    /// there is no load to observe. Nothing outside this census reads a slot
    /// from here; the runtime records slots from the loader's own write.
    slots: Vec<(u64, u64)>,
}

/// Read the TSV manifest written by `scripts/blocker-report.py`.
///
/// Format: `key<TAB>value` header lines, then one `function<TAB>name<TAB>address
/// <TAB>offset<TAB>size` line per function. A hand-rolled format keeps the
/// example free of a JSON or serde dependency for an input only one script
/// writes.
fn read_manifest(path: &Path) -> Result<LibraryImage, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let mut name = String::new();
    let mut package = String::new();
    let mut deb_sha256 = String::new();
    let mut image_path: Option<PathBuf> = None;
    let mut raw = Vec::new();
    let mut slots = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["library", value] => name = (*value).to_owned(),
            ["package", value] => package = (*value).to_owned(),
            ["deb_sha256", value] => deb_sha256 = (*value).to_owned(),
            ["image", value] => image_path = Some(PathBuf::from(value)),
            ["function", symbol, address, offset, size] => {
                let address = parse_number(address)
                    .ok_or_else(|| format!("bad address in manifest line: {line}"))?;
                let offset = parse_number(offset)
                    .ok_or_else(|| format!("bad offset in manifest line: {line}"))?;
                let size = parse_number(size)
                    .ok_or_else(|| format!("bad size in manifest line: {line}"))?;
                raw.push((symbol.to_string(), address, offset as usize, size as usize));
            }
            ["slot", place, value, ..] => {
                let place = parse_number(place)
                    .ok_or_else(|| format!("bad slot address in manifest line: {line}"))?;
                let value = parse_number(value)
                    .ok_or_else(|| format!("bad slot value in manifest line: {line}"))?;
                slots.push((place, value));
            }
            _ => return Err(format!("unrecognised manifest line: {line}")),
        }
    }
    let image_path = image_path.ok_or_else(|| "manifest has no image line".to_owned())?;
    let bytes = std::fs::read(&image_path).map_err(|error| error.to_string())?;
    let functions = raw
        .into_iter()
        .map(|(name, address, offset, size)| FunctionRow {
            name,
            address,
            offset,
            size,
        })
        .collect();
    Ok(LibraryImage {
        name,
        package,
        deb_sha256,
        bytes,
        functions,
        slots,
    })
}

/// A code map holding every function the manifest names, at the address the
/// manifest gives it. Overlapping regions are the same rule `code_map_for`
/// uses: an alias at an address already taken is skipped, not an error.
fn build_code_map(library: &LibraryImage) -> translation_core::CodeMap {
    // The same builder the runtime loader uses, so the census and the
    // production path cannot map one image differently. It splits every body at
    // its call sites, which is what the dispatcher needs to re-enter a caller.
    // The rows are this file's, the map is not: the splitting lives in the
    // library, behind the same function the guard test compares with the loader's
    // builder, so the census cannot map an image its own way.
    let rows: Vec<(u64, u64, u64)> = library
        .functions
        .iter()
        .map(|function| {
            (
                function.address,
                function.offset as u64,
                function.size as u64,
            )
        })
        .collect();
    proxy_bridge::code_map::code_map_from_function_rows(&rows, &library.bytes, &library.slots)
        .expect("the corpus map has no overlapping region a body does not already name")
}

/// The same map with every derived slot removed, for the isolation control.
fn without_slots(
    map: &translation_core::CodeMap,
    library: &LibraryImage,
) -> translation_core::CodeMap {
    let mut bare = translation_core::CodeMap::new();
    for address in map.addresses() {
        if let Some(code) = map.body_at(address) {
            let _ = bare.insert(address, code.to_vec());
        }
    }
    let _ = library;
    bare
}

fn parse_number(text: &str) -> Option<u64> {
    let text = text.trim();
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse::<u64>().ok(),
    }
}

/// Load a shared object through the runtime loader and select its functions.
///
/// Kept because it is the honest path when the image loads: it is the loader
/// that decides whether a library is usable at all. It fails on any image with
/// a relocation the loader refuses, which after the M1 work includes every
/// library carrying `TLS_TPREL64` relocations, `libc.so.6` among them.
fn load_through_loader(so_path: &Path, names_path: &Path) -> Result<LibraryImage, String> {
    let library = LoadedLibrary::load(so_path).map_err(|error| error.to_string())?;
    let bytes = std::fs::read(so_path).map_err(|error| error.to_string())?;
    let names = std::fs::read_to_string(names_path).map_err(|error| error.to_string())?;
    let mut functions = Vec::new();
    for name in names.lines() {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let Ok(symbol) = library.symbol(name) else {
            continue;
        };
        if symbol.size == 0 {
            continue;
        }
        let Some(address) = symbol.address.checked_sub(library.base()) else {
            continue;
        };
        functions.push(FunctionRow {
            name: symbol.name.clone(),
            address: symbol.address,
            offset: address as usize,
            size: symbol.size as usize,
        });
    }
    Ok(LibraryImage {
        name: so_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| so_path.display().to_string()),
        package: "loaded through the runtime loader".to_owned(),
        deb_sha256: String::new(),
        bytes,
        functions,
        slots: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// Analysis
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct CauseStat {
    /// Functions whose cause set contains this cause.
    affected: usize,
    /// Functions this cause blocks on its own.
    sole: usize,
    /// `symbol+0xoffset` of a function where this cause appears.
    example: String,
}

#[derive(Clone)]
struct LibraryTally {
    name: String,
    package: String,
    deb_sha256: String,
    functions: usize,
    lowered: usize,
    words: usize,
    words_in_lowered: usize,
}

struct Step {
    causes: Vec<String>,
    added: usize,
    lowered_after: usize,
}

struct Report {
    libraries: Vec<LibraryTally>,
    causes: BTreeMap<String, CauseStat>,
    blocked_functions: Vec<BlockedFunction>,
    steps: Vec<Step>,
    unattributed: Vec<String>,
    disagreements: Vec<String>,
    skipped: Vec<String>,
    total_functions: usize,
    total_lowered: usize,
    total_words: usize,
    total_words_in_lowered: usize,
    distinct_words: usize,
    distinct_words_lowered: usize,
    weighted_words: usize,
    weighted_words_lowered: usize,
}

/// The reduced form: everything the tables need and nothing that holds code.
///
/// A function's blocker set decides whether it lowers once the fixed set contains
/// it, so the greedy order is computable from these sets alone. The bodies, the
/// unit and the library bytes are not part of the reduction, which is what lets
/// the corpus be measured one library at a time on a machine that cannot hold
/// twenty of them.
struct Reduced {
    tallies: Vec<LibraryTally>,
    causes: BTreeMap<String, CauseStat>,
    blocked_functions: Vec<BlockedFunction>,
    unattributed: Vec<String>,
    word_counts: BTreeMap<u32, usize>,
    disagreements: Vec<String>,
    skipped: Vec<String>,
}

fn analyse(
    libraries: &[LibraryImage],
    top: usize,
    map_path: bool,
    slots_in_map: bool,
    dump_path: Option<&Path>,
    options: translation_core::Options,
) -> Report {
    let reduced = reduce(libraries, map_path, slots_in_map, dump_path, options);
    report_from(&reduced, top)
}

fn reduce(
    libraries: &[LibraryImage],
    map_path: bool,
    slots_in_map: bool,
    dump_path: Option<&Path>,
    options: translation_core::Options,
) -> Reduced {
    let backend = TranslatorBackend::new();
    let mut tallies: Vec<LibraryTally> = libraries
        .iter()
        .map(|library| LibraryTally {
            name: library.name.clone(),
            package: library.package.clone(),
            deb_sha256: library.deb_sha256.clone(),
            functions: 0,
            lowered: 0,
            words: 0,
            words_in_lowered: 0,
        })
        .collect();
    let mut causes: BTreeMap<String, CauseStat> = BTreeMap::new();
    let mut blocked_functions: Vec<BlockedFunction> = Vec::new();
    let mut dump: Option<Vec<u8>> = dump_path.map(|_| Vec::new());
    let mut unattributed: Vec<String> = Vec::new();
    let mut disagreements = Vec::new();
    let mut skipped = Vec::new();
    let mut word_counts: BTreeMap<u32, usize> = BTreeMap::new();

    for (index, library) in libraries.iter().enumerate() {
        let addresses = function_index(library);
        // The map path asks the runtime whether a body lowers, which is the
        // on-demand question: a call out of the body is not resolved here, so a
        // caller is never refused for a callee's reason.
        if map_path && slots_in_map {
            // Said in the output, every run, because the number below rests on
            // it: the slots are derived from the relocation tables, not read out
            // of a load. The runtime loader refuses these images before it
            // writes anything, so there is no load to observe.
            eprintln!(
                "{}: {} GOT slots derived from the relocation tables (a model of what the loader would write, not a load)",
                library.name,
                library.slots.len()
            );
        }
        let runtime = map_path.then(|| {
            let mut map = build_code_map(library);
            if !slots_in_map {
                map = without_slots(&map, library);
            }
            TranslationRuntime::new(map)
        });
        for function in &library.functions {
            let end = function.offset.saturating_add(function.size);
            let Some(code) = library.bytes.get(function.offset..end) else {
                skipped.push(format!(
                    "{}:{} is outside the image file",
                    library.name, function.name
                ));
                continue;
            };
            if code.len() < 4 || !code.len().is_multiple_of(4) {
                skipped.push(format!(
                    "{}:{} is {} bytes, not a whole number of instructions",
                    library.name,
                    function.name,
                    code.len()
                ));
                continue;
            }
            let tally = &mut tallies[index];
            tally.functions += 1;
            tally.words += code.len() / 4;
            for chunk in code.as_chunks::<4>().0 {
                *word_counts.entry(u32::from_le_bytes(*chunk)).or_default() += 1;
            }

            let bodies = unit_bodies(function, code, library, &addresses);
            let verdict: Result<(), TranslationError> = match &runtime {
                Some(runtime) => runtime.translates(function.address),
                None => backend
                    .translate_with_options(
                        &TranslationRequest {
                            code,
                            guest_address: function.address,
                        },
                        options,
                    )
                    .or_else(|_| {
                        backend.translate_unit_with_options(
                            &TranslationUnit::new(&bodies, function.address),
                            options,
                        )
                    })
                    .map(|_| ()),
            };
            let mut found = scan_function(&bodies, &backend, library, &addresses);
            if runtime.is_some() {
                found.remove(CAUSE_CALL_OUTSIDE);
                found.remove(CAUSE_BRANCH_OUTSIDE);
            }

            match (&verdict, found.is_empty()) {
                (Ok(_), true) => {
                    tally.lowered += 1;
                    tally.words_in_lowered += code.len() / 4;
                    if let Some(dump) = dump.as_mut() {
                        // The same two offers the verdict came from, re-run to
                        // get the bytes: the body alone, then the unit.
                        let block = backend
                            .translate_with_options(
                                &TranslationRequest {
                                    code,
                                    guest_address: function.address,
                                },
                                options,
                            )
                            .or_else(|_| {
                                backend.translate_unit_with_options(
                                    &TranslationUnit::new(&bodies, function.address),
                                    options,
                                )
                            });
                        if let Ok(block) = block
                            && let Some(bytes) = block.code()
                        {
                            dump.extend_from_slice(bytes);
                        }
                    }
                }
                (Ok(_), false) => disagreements.push(format!(
                    "{}:{} lowers, but the word scan found {} blocker(s): {}",
                    library.name,
                    function.name,
                    found.len(),
                    found.keys().cloned().collect::<Vec<_>>().join(", ")
                )),
                (Err(error), true) => {
                    disagreements.push(format!(
                        "{}:{} does not lower ({error}), but no single word explains it",
                        library.name, function.name
                    ));
                    // Blocked with nothing to name: the function still gets a
                    // record, with an empty cause set, so the record names every
                    // blocked function and not only the explained ones.
                    match BlockedFunction::new(
                        library.name.as_str(),
                        function.name.as_str(),
                        function.address,
                        BTreeSet::new(),
                    ) {
                        Ok(record) => blocked_functions.push(record),
                        Err(error) => disagreements.push(format!(
                            "{}:{} is blocked but cannot be recorded: {error}",
                            library.name, function.name
                        )),
                    }
                }
                (Err(_), false) => {
                    let sole = found.len() == 1;
                    // The attribution check: a cause has to name a word inside
                    // this function's own body. A cause whose word is outside
                    // it, or a record with no cause at all, is a defect in
                    // attribution rather than a finding about the translator.
                    // The example names the symbol the word was found in, so the
                    // symbol has to be this function as well as the offset being
                    // inside its size: a callee's word inside the caller's size
                    // range is still the callee's word.
                    let attributed = found.values().any(|example| {
                        let Some((symbol, hex)) = example.rsplit_once("+0x") else {
                            return false;
                        };
                        symbol == function.name
                            && usize::from_str_radix(hex, 16)
                                .is_ok_and(|offset| offset < function.size)
                    });
                    if !attributed {
                        unattributed.push(format!(
                            "{}:{} 0x{:x} causes [{}]",
                            library.name,
                            function.name,
                            function.address,
                            found.keys().cloned().collect::<Vec<_>>().join("; ")
                        ));
                    }
                    for (cause, example) in &found {
                        let entry = causes.entry(cause.clone()).or_insert_with(|| CauseStat {
                            affected: 0,
                            sole: 0,
                            example: String::new(),
                        });
                        entry.affected += 1;
                        if sole {
                            entry.sole += 1;
                        }
                        // The representative function for a cause is the smallest name
                        // that carries it, a total order over the candidates rather than
                        // the order they were met in: an artifact whose report changes
                        // when the corpus is reordered is not reproducible.
                        if entry.example.is_empty() || example < &entry.example {
                            entry.example = example.clone();
                        }
                    }
                    // The record is the identity of this refusal: the row it
                    // is counted under is not stable, but the function is.
                    match BlockedFunction::new(
                        library.name.as_str(),
                        function.name.as_str(),
                        function.address,
                        found.keys().cloned().collect(),
                    ) {
                        Ok(record) => blocked_functions.push(record),
                        Err(error) => disagreements.push(format!(
                            "{}:{} is blocked but cannot be recorded: {error}",
                            library.name, function.name
                        )),
                    }
                }
            }
        }
    }

    if let (Some(path), Some(bytes)) = (dump_path, dump.as_ref())
        && let Err(error) = std::fs::write(path, bytes)
    {
        eprintln!("cannot write {}: {error}", path.display());
        std::process::exit(1);
    }

    Reduced {
        tallies,
        causes,
        blocked_functions,
        unattributed,
        word_counts,
        disagreements,
        skipped,
    }
}

fn report_from(reduced: &Reduced, top: usize) -> Report {
    let backend = TranslatorBackend::new();
    let tallies = reduced.tallies.clone();
    let blocked_functions = reduced.blocked_functions.clone();
    let blocked_sets: Vec<BTreeSet<String>> = blocked_functions
        .iter()
        .map(|record| record.causes().clone())
        .collect();
    let word_counts = &reduced.word_counts;
    let disagreements = reduced.disagreements.clone();
    let skipped = reduced.skipped.clone();
    let causes = reduced.causes.clone();
    let steps = greedy(&blocked_sets, top);

    // Instruction share, weighted by how often each distinct word appears. A
    // word is judged in a two-instruction body so the translator's own decode
    // and supported set decide; a branch whose target falls outside that body
    // is a target error, not an unsupported instruction, so it counts as
    // supported. This is the number docs/COVERAGE.md has recorded since the
    // first measurement, so it is kept even though the blocker ranking above is
    // the more useful view.
    let mut weighted_words = 0usize;
    let mut weighted_words_lowered = 0usize;
    let mut distinct_words = 0usize;
    let mut distinct_words_lowered = 0usize;
    for (word, count) in word_counts {
        weighted_words += count;
        distinct_words += 1;
        let body: Vec<u8> = word
            .to_le_bytes()
            .into_iter()
            .chain(RET.to_le_bytes())
            .collect();
        let supported = match backend.translate(&TranslationRequest {
            code: &body,
            guest_address: 0,
        }) {
            Ok(_) | Err(TranslationError::InvalidBranchTarget { .. }) => true,
            Err(_) => false,
        };
        if supported {
            weighted_words_lowered += count;
            distinct_words_lowered += 1;
        }
    }

    let total_functions = tallies.iter().map(|tally| tally.functions).sum();
    let total_lowered = tallies.iter().map(|tally| tally.lowered).sum();
    let total_words = tallies.iter().map(|tally| tally.words).sum();
    let total_words_in_lowered: usize = tallies.iter().map(|tally| tally.words_in_lowered).sum();
    Report {
        libraries: tallies,
        causes,
        blocked_functions,
        unattributed: reduced.unattributed.clone(),
        steps,
        disagreements,
        skipped,
        total_functions,
        total_lowered,
        total_words,
        total_words_in_lowered,
        distinct_words,
        distinct_words_lowered,
        weighted_words,
        weighted_words_lowered,
    }
}

/// Which instructions the translator will actually look at.
///
/// `TranslatorBackend::translate` walks basic blocks from the first
/// instruction and only validates what it reaches, so a refusal in dead code
/// blocks nothing. This mirrors that walk, and any place it disagrees with the
/// translator shows up in the disagreement list rather than being resolved by
/// hand.
fn reachable(code: &[u8]) -> Vec<bool> {
    let count = code.len() / 4;
    let mut seen = vec![false; count];
    let mut stack = vec![0usize];
    while let Some(index) = stack.pop() {
        if index >= count || seen[index] {
            continue;
        }
        seen[index] = true;
        let word = u32::from_le_bytes(
            code[index * 4..index * 4 + 4]
                .try_into()
                .expect("four bytes"),
        );
        let Ok(instruction) = arm64::decode(word, index * 4) else {
            // A refused word ends the block: nothing after it is reached.
            continue;
        };
        let displacement = match &instruction {
            Arm64Instruction::Branch { displacement }
            | Arm64Instruction::BranchCondition { displacement, .. }
            | Arm64Instruction::CompareBranch { displacement, .. }
            | Arm64Instruction::CompareBranch32 { displacement, .. }
            | Arm64Instruction::TestBitBranch { displacement, .. } => Some(*displacement),
            _ => None,
        };
        if let Some(displacement) = displacement {
            let target = (index * 4) as i64 + displacement;
            if target >= 0 && target % 4 == 0 {
                stack.push((target / 4) as usize);
            }
            if matches!(instruction, Arm64Instruction::Branch { .. }) {
                continue;
            }
        }
        match &instruction {
            Arm64Instruction::Return => {}
            // A call returns, so the next instruction is reached. An indirect
            // branch or call used to end the walk here because the decoder
            // refused the word; now that BR and BLR decode, the walk continues
            // past them. That is optimistic for a `BR`, which does not fall
            // through, and it is a change in the instrument's stop condition, not
            // in the corpus: causes move between rows because the scan now reads
            // code the earlier scan never looked at.
            _ => stack.push(index + 1),
        }
    }
    seen
}

/// Every cause that appears in one unit, not only the first, each with an
/// example naming the function that carries the instruction.
///
/// The unit is the function itself plus every function its direct `bl`
/// instructions reach inside the same library, so a callee's blockers are this
/// function's blockers and are named where they live.
fn scan_function(
    bodies: &[UnitBody<'_>],
    backend: &TranslatorBackend,
    library: &LibraryImage,
    index: &BTreeMap<u64, usize>,
) -> BTreeMap<String, String> {
    let addresses = unit_addresses(bodies);
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    for body in bodies {
        let name = index
            .get(&body.address)
            .map(|row| library.functions[*row].name.as_str())
            .unwrap_or("?");
        for (cause, example) in scan_body(name, body.address, body.code, backend, &addresses) {
            found.entry(cause).or_insert(example);
        }
    }
    found
}

/// Every instruction address in the unit, which is the set the translator
/// resolves a branch or call against.
fn unit_addresses(bodies: &[UnitBody<'_>]) -> BTreeSet<u64> {
    let mut addresses = BTreeSet::new();
    for body in bodies {
        for index in 0..body.code.len() / 4 {
            addresses.insert(body.address + (index as u64) * 4);
        }
    }
    addresses
}

/// Every cause in one body's reachable instructions, keyed by cause, valued by
/// `name+0xoffset` of the first instruction that carries it.
fn scan_body(
    name: &str,
    address: u64,
    code: &[u8],
    backend: &TranslatorBackend,
    unit: &BTreeSet<u64>,
) -> BTreeMap<String, String> {
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    let reached = reachable(code);
    for (position, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
        if !reached[position] {
            continue;
        }
        let word = u32::from_le_bytes(*chunk);
        let offset = position * 4;
        for cause in word_causes(address, word, offset, backend, unit) {
            found
                .entry(cause)
                .or_insert_with(|| format!("{name}+0x{offset:x}"));
        }
    }
    if !code.len().is_multiple_of(4) {
        let offset = code.len() - code.len() % 4;
        found
            .entry("truncated instruction at the end of the function".to_owned())
            .or_insert_with(|| format!("{name}+0x{offset:x}"));
    }
    found
}

/// The functions a direct `bl` in this code targets, as indices into the
/// library's function list, in first-seen order and without repeats.
fn call_targets(
    function: &FunctionRow,
    code: &[u8],
    library: &LibraryImage,
    index: &BTreeMap<u64, usize>,
) -> Vec<usize> {
    let mut targets: Vec<usize> = Vec::new();
    for (position, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
        let word = u32::from_le_bytes(*chunk);
        let Ok(Arm64Instruction::BranchLink { displacement }) = arm64::decode(word, position * 4)
        else {
            continue;
        };
        let address = function.address as i64 + (position as i64) * 4 + displacement;
        if address < 0 {
            continue;
        }
        let Some(&callee) = index.get(&(address as u64)) else {
            continue;
        };
        if library.functions[callee].address == function.address || targets.contains(&callee) {
            continue;
        }
        targets.push(callee);
    }
    targets
}

/// The whole-instruction bytes of one function, or `None` when the symbol's
/// range does not describe a body the translator could be given.
fn body_code<'a>(function: &FunctionRow, library: &'a LibraryImage) -> Option<&'a [u8]> {
    let end = function.offset.saturating_add(function.size);
    let code = library.bytes.get(function.offset..end)?;
    if code.is_empty() || !code.len().is_multiple_of(4) {
        return None;
    }
    Some(code)
}

/// Address to function index, so a `bl` target can be resolved without scanning
/// the symbol list.
fn function_index(library: &LibraryImage) -> BTreeMap<u64, usize> {
    let mut index = BTreeMap::new();
    for (position, function) in library.functions.iter().enumerate() {
        index.entry(function.address).or_insert(position);
    }
    index
}

/// The unit this harness measures: the function's own body, then the body of
/// every function its direct `bl` instructions reach in the same library.
fn unit_bodies<'a>(
    function: &FunctionRow,
    code: &'a [u8],
    library: &'a LibraryImage,
    index: &BTreeMap<u64, usize>,
) -> Vec<UnitBody<'a>> {
    let mut bodies = vec![UnitBody {
        address: function.address,
        code,
    }];
    for callee in call_targets(function, code, library, index) {
        let row = &library.functions[callee];
        let Some(callee_code) = body_code(row, library) else {
            continue;
        };
        bodies.push(UnitBody {
            address: row.address,
            code: callee_code,
        });
    }
    bodies
}

/// Why this one word stops the function, if it does.
///
/// The word is judged inside a two-instruction body so the translator's own
/// supported set decides, and a branch or call is judged against the unit's
/// instruction addresses, which is the set the translator itself resolves a
/// target against. A call whose target has no body in the unit is a cause; a
/// call into a body the unit contains is not, because the translator is asked
/// about it with that body present.
fn word_causes(
    address: u64,
    word: u32,
    offset: usize,
    backend: &TranslatorBackend,
    unit: &BTreeSet<u64>,
) -> Vec<String> {
    let mut causes = Vec::new();
    let Ok(instruction) = arm64::decode(word, offset) else {
        causes.push(decoder_cause(word));
        return causes;
    };
    if let Some(displacement) = branch_displacement(&instruction) {
        let target = address as i64 + offset as i64 + displacement;
        if target < 0 || !unit.contains(&(target as u64)) {
            causes.push(
                if matches!(instruction, Arm64Instruction::BranchLink { .. }) {
                    CAUSE_CALL_OUTSIDE.to_owned()
                } else {
                    CAUSE_BRANCH_OUTSIDE.to_owned()
                },
            );
        }
    }
    let body: Vec<u8> = word
        .to_le_bytes()
        .into_iter()
        .chain(RET.to_le_bytes())
        .collect();
    match backend.translate(&TranslationRequest {
        code: &body,
        guest_address: 0,
    }) {
        Ok(_) => {}
        // The one-instruction body ends at the second word, so a branch that
        // leaves it is expected; the unit check above already judged it.
        Err(TranslationError::InvalidBranchTarget { .. }) => {}
        Err(TranslationError::UnsupportedRegister { register, .. }) => {
            causes.push(format!("{CAUSE_REGISTER} (X{register})"));
        }
        Err(TranslationError::UnsupportedInstruction { .. }) => {
            causes.push(instruction_cause(&instruction));
        }
        // The translator now refuses these by name instead of calling them an
        // unsupported word. The cause keeps the name it had while the decoder
        // refused the word, so the functions move between buckets and the row
        // that counts them does not change meaning.
        Err(
            TranslationError::IndirectCall { .. }
            | TranslationError::IndirectCallOutsideBody { .. },
        ) => causes.push(CAUSE_INDIRECT.to_owned()),
        Err(other) => causes.push(format!("other: {other}")),
    }
    causes
}

/// Name the cause of a decoded instruction the translator refuses.
fn instruction_cause(instruction: &Arm64Instruction) -> String {
    match instruction {
        // A branch through a register is the same cause it was while the
        // decoder refused the word: the row moves from the decoder bucket to
        // the translator bucket, and the functions it counts do not move.
        Arm64Instruction::BranchRegister { .. } | Arm64Instruction::BranchLinkRegister { .. } => {
            CAUSE_INDIRECT.to_owned()
        }
        Arm64Instruction::ReadSystemRegister { register, .. } => match register {
            SystemRegister::ThreadPointerEl0 | SystemRegister::ThreadPointer2El0 => {
                CAUSE_THREAD_POINTER.to_owned()
            }
            other => format!("translator refuses system register {other:?}"),
        },
        other => format!("translator refuses {}", variant_name(other)),
    }
}

/// The signed byte displacement of a direct branch or call, if this is one.
fn branch_displacement(instruction: &Arm64Instruction) -> Option<i64> {
    match instruction {
        Arm64Instruction::Branch { displacement }
        | Arm64Instruction::BranchCondition { displacement, .. }
        | Arm64Instruction::CompareBranch { displacement, .. }
        | Arm64Instruction::CompareBranch32 { displacement, .. }
        | Arm64Instruction::TestBitBranch { displacement, .. }
        | Arm64Instruction::BranchLink { displacement } => Some(*displacement),
        _ => None,
    }
}

fn variant_name(instruction: &Arm64Instruction) -> String {
    let text = format!("{instruction:?}");
    text.split([' ', '{']).next().unwrap_or("?").to_owned()
}

/// Name a word the decoder itself refuses, by encoding family and form.
fn decoder_cause(word: u32) -> String {
    // Two causes are worth naming on their own, because each is a feature rather
    // than an encoding corner: an indirect call, and a system call - which used
    // to be the first entry here and no longer is, because #221 decodes `svc` and
    // the engine surfaces it. Everything else falls back to family and form.
    if word & 0xffff_fc1f == 0xd63f_0000 || word & 0xffff_fc1f == 0xd61f_0000 {
        return CAUSE_INDIRECT.to_owned();
    }
    let (family, form) = classify(word);
    format!("decoder refuses: {family} / {form}")
}

/// Group a refused word by the encoding family and form it belongs to.
///
/// The decoder refuses these, so the classification is by the top-level opcode
/// fields of the A64 encoding rather than by a decoded instruction: bits 28:26
/// pick out the immediate, branch and SVE groups, and bits 27:25 separate loads
/// and stores from register data processing and SIMD/FP. The form is the next
/// field down where it names a real subgroup, and `other` where it does not. It
/// is coarse on purpose: the question is which handful of features carry the
/// missing share, not which exact mnemonic each word is.
fn classify(word: u32) -> (&'static str, &'static str) {
    match word & 0x1c00_0000 {
        0x1400_0000 => ("branches, exception and system", form_branch(word)),
        0x1000_0000 => ("data processing immediate", form_immediate(word)),
        _ => {
            if word & 0x0e00_0000 == 0x0e00_0000 {
                ("SIMD and floating point", "data processing")
            } else if word & 0x0a00_0000 == 0x0a00_0000 {
                ("data processing register", form_register(word))
            } else if word & 0x0a00_0000 == 0x0800_0000 {
                ("loads and stores", form_load_store(word))
            } else if word & 0x1c00_0000 == 0x0400_0000 {
                ("SVE", "vector")
            } else {
                ("reserved or unallocated", "reserved")
            }
        }
    }
}

fn form_immediate(word: u32) -> &'static str {
    match (word >> 23) & 0b111 {
        0b000 | 0b001 => "PC-relative addressing (ADR/ADRP)",
        0b010 | 0b011 => "add/subtract immediate",
        0b100 => "logical immediate",
        0b101 => "move wide immediate",
        0b110 => "bitfield",
        0b111 => "extract",
        _ => "other",
    }
}

fn form_branch(word: u32) -> &'static str {
    if word & 0xffc0_0000 == 0xd500_0000 {
        return "system register access (MRS/MSR)";
    }
    if word & 0xffc0_0000 == 0xd400_0000 {
        return "exception generation (SVC/BRK/HLT)";
    }
    if word & 0xffc0_0000 == 0xd500_0000 || word & 0xffff_f01f == 0xd503_201f {
        return "hint or barrier";
    }
    if word & 0xfc00_0000 == 0x9400_0000 {
        return "branch with link (BL)";
    }
    if word & 0xfc00_0000 == 0x1400_0000 {
        return "unconditional branch (B)";
    }
    if word & 0xff00_0010 == 0x5400_0000 {
        return "conditional branch (B.cond)";
    }
    if word & 0x7e00_0000 == 0x3400_0000 {
        return "compare and branch (CBZ/CBNZ)";
    }
    if word & 0x7e00_0000 == 0x3600_0000 {
        return "test bit and branch (TBZ/TBNZ)";
    }
    "other"
}

fn form_load_store(word: u32) -> &'static str {
    match (word >> 27) & 0b111 {
        0b111 => match (word >> 24) & 0b11 {
            0b00 => "register, unscaled, pre/post-indexed or unprivileged",
            0b01 => "register, unsigned immediate",
            0b10 => "register, register offset",
            _ => "register, atomic",
        },
        0b101 => "pair",
        0b011 => "exclusive or atomic",
        0b001 => "literal",
        _ => "other",
    }
}

fn form_register(word: u32) -> &'static str {
    match (word >> 24) & 0b1_1111 {
        0b0_1010 => "logical, shifted register",
        0b0_1011 => "add/subtract, shifted register",
        0b1_1011 => "add/subtract, extended register",
        0b1_1010 => "conditional select or compare",
        0b1_1000 => "conditional compare",
        0b0_1000 | 0b1_1001 => "add/subtract with carry or two source",
        _ => "other",
    }
}

/// Greedy order: fix the cause that unlocks the most functions, repeat.
///
/// A function is unlocked by a set of causes once every cause in its set is
/// fixed. A cause that unlocks nothing on its own can still matter in a pair,
/// so when no single cause adds anything the best pair is taken and named.
fn greedy(blocked: &[BTreeSet<String>], limit: usize) -> Vec<Step> {
    // A function blocked with no cause cannot be unlocked by fixing anything, so
    // it stays out of the order: an empty set would otherwise read as a set that
    // every candidate unlocks.
    let mut remaining: Vec<&BTreeSet<String>> =
        blocked.iter().filter(|set| !set.is_empty()).collect();
    let mut fixed: BTreeSet<String> = BTreeSet::new();
    let mut steps = Vec::new();
    let mut lowered = 0usize;
    while !remaining.is_empty() && steps.len() < limit {
        let mut candidates: BTreeSet<String> = BTreeSet::new();
        for set in &remaining {
            for cause in set.iter() {
                if !fixed.contains(cause) {
                    candidates.insert(cause.clone());
                }
            }
        }
        let mut best: Option<(usize, String)> = None;
        for candidate in &candidates {
            let count = remaining
                .iter()
                .filter(|set| {
                    set.iter()
                        .all(|cause| fixed.contains(cause) || cause == candidate)
                })
                .count();
            match &best {
                Some((best_count, best_cause)) => {
                    if count > *best_count || (count == *best_count && candidate < best_cause) {
                        best = Some((count, candidate.clone()));
                    }
                }
                None => best = Some((count, candidate.clone())),
            }
        }
        let Some((best_count, best_cause)) = best else {
            break;
        };
        let chosen: Vec<String> = if best_count > 0 {
            vec![best_cause]
        } else {
            // No single cause adds anything: take the best pair.
            let causes: Vec<String> = candidates.iter().cloned().collect();
            let mut best_pair: Option<(usize, String, String)> = None;
            for (first_index, first) in causes.iter().enumerate() {
                for second in causes.iter().skip(first_index + 1) {
                    let count = remaining
                        .iter()
                        .filter(|set| {
                            set.iter().all(|cause| {
                                fixed.contains(cause) || cause == first || cause == second
                            })
                        })
                        .count();
                    let better = match &best_pair {
                        Some((best_count, best_first, best_second)) => {
                            count > *best_count
                                || (count == *best_count
                                    && (first, second) < (best_first, best_second))
                        }
                        None => true,
                    };
                    if better {
                        best_pair = Some((count, first.clone(), second.clone()));
                    }
                }
            }
            match best_pair {
                Some((count, first, second)) if count > 0 => {
                    lowered += count;
                    remaining.retain(|set| {
                        !set.iter().all(|cause| {
                            fixed.contains(cause) || cause == &first || cause == &second
                        })
                    });
                    fixed.insert(first.clone());
                    fixed.insert(second.clone());
                    steps.push(Step {
                        causes: vec![first, second],
                        added: count,
                        lowered_after: lowered,
                    });
                    continue;
                }
                _ => break,
            }
        };
        for cause in &chosen {
            fixed.insert(cause.clone());
        }
        let mut added = 0usize;
        remaining.retain(|set| {
            let unlocked = set.iter().all(|cause| fixed.contains(cause));
            if unlocked {
                added += 1;
            }
            !unlocked
        });
        lowered += added;
        steps.push(Step {
            causes: chosen,
            added,
            lowered_after: lowered,
        });
    }
    steps
}

// ---------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------

fn print_report(report: &Report, top: usize) {
    println!("unit: {UNIT_DESCRIPTION}");
    println!(
        "functions: {} of {} lower end to end ({:.1}%)",
        report.total_lowered,
        report.total_functions,
        percent(report.total_lowered, report.total_functions)
    );
    println!(
        "  lower end to end means every instruction in the function is in the supported \
         subset and translates. It does not mean the function runs, and it does not mean it \
         gives the right result: imports, relocations, thread-local storage and the syscall \
         surface can still stop it, and nothing here executes the code."
    );
    println!(
        "instructions in those functions: {} of {} ({:.1}%)",
        report.total_words_in_lowered,
        report.total_words,
        percent(report.total_words_in_lowered, report.total_words)
    );
    println!(
        "distinct words: {} of {} lower; weighted by occurrence: {} of {} ({:.1}%)",
        report.distinct_words_lowered,
        report.distinct_words,
        report.weighted_words_lowered,
        report.weighted_words,
        percent(report.weighted_words_lowered, report.weighted_words)
    );

    if report.libraries.len() > 1 {
        println!("\nper library:");
        for library in &report.libraries {
            println!(
                "  {:<22} {:>6} of {:>6} functions ({:>5.1}%)  {}  {}",
                library.name,
                library.lowered,
                library.functions,
                percent(library.lowered, library.functions),
                library.package,
                library.deb_sha256
            );
        }
    } else if let Some(library) = report.libraries.first() {
        println!("library: {} ({})", library.name, library.package);
    }

    let mut ranked: Vec<(&String, &CauseStat)> = report.causes.iter().collect();
    ranked.sort_by(|left, right| {
        right
            .1
            .sole
            .cmp(&left.1.sole)
            .then(right.1.affected.cmp(&left.1.affected))
            .then(left.0.cmp(right.0))
    });

    println!("\nblockers, ranked by functions unlocked on their own:");
    for (cause, stat) in ranked.iter().take(top) {
        let after = report.total_lowered + stat.sole;
        println!(
            "  fix {cause}: +{} functions ({:.1}% -> {:.1}%), {} function(s) affected in total, e.g. {}",
            stat.sole,
            percent(report.total_lowered, report.total_functions),
            percent(after, report.total_functions),
            stat.affected,
            stat.example
        );
    }
    if ranked.iter().all(|(_, stat)| stat.sole == 0) {
        println!(
            "  no cause unlocks a function on its own: every blocked function needs at least two fixes"
        );
    }

    println!("\ngreedy order, each step assuming the previous ones are fixed:");
    for (index, step) in report.steps.iter().enumerate() {
        let running = report.total_lowered + step.lowered_after;
        let label = if step.causes.len() == 1 {
            step.causes[0].clone()
        } else {
            format!("{} and {}", step.causes[0], step.causes[1])
        };
        println!(
            "  {}. {label}: +{} functions (running {} of {}, {:.1}%)",
            index + 1,
            step.added,
            running,
            report.total_functions,
            percent(running, report.total_functions)
        );
    }

    if !report.disagreements.is_empty() {
        println!(
            "\nwhere the translator and the word scan disagree ({}):",
            report.disagreements.len()
        );
        for line in report.disagreements.iter().take(top) {
            println!("  {line}");
        }
    }
    if !report.skipped.is_empty() {
        println!("\nskipped ({}):", report.skipped.len());
        for line in report.skipped.iter().take(top) {
            println!("  {line}");
        }
    }
}

fn write_json(report: &Report, path: &Path) {
    let mut out = String::new();
    let _ = writeln!(out, "{{\n  \"unit\": {},", quote(UNIT_DESCRIPTION));
    out.push_str("  \"libraries\": [\n");
    for (index, library) in report.libraries.iter().enumerate() {
        let _ = writeln!(
            out,
            "    {{\"name\": {}, \"package\": {}, \"deb_sha256\": {}, \"functions\": {}, \
             \"lowered\": {}, \"percent\": {:.2}, \"words\": {}, \"words_in_lowered\": {}}}{}\n",
            quote(&library.name),
            quote(&library.package),
            quote(&library.deb_sha256),
            library.functions,
            library.lowered,
            percent(library.lowered, library.functions),
            library.words,
            library.words_in_lowered,
            if index + 1 == report.libraries.len() {
                ""
            } else {
                ","
            }
        );
    }
    let _ = writeln!(
        out,
        "  ],\n  \"total\": {{\"functions\": {}, \"lowered\": {}, \"percent\": {:.2}, \
         \"words\": {}, \"words_in_lowered\": {}, \"distinct_words\": {}, \
         \"distinct_words_lowered\": {}, \"weighted_words\": {}, \
         \"weighted_words_lowered\": {}}},",
        report.total_functions,
        report.total_lowered,
        percent(report.total_lowered, report.total_functions),
        report.total_words,
        report.total_words_in_lowered,
        report.distinct_words,
        report.distinct_words_lowered,
        report.weighted_words,
        report.weighted_words_lowered
    );
    out.push_str("  \"causes\": [\n");
    let mut ranked: Vec<(&String, &CauseStat)> = report.causes.iter().collect();
    ranked.sort_by(|left, right| {
        right
            .1
            .sole
            .cmp(&left.1.sole)
            .then(right.1.affected.cmp(&left.1.affected))
            .then(left.0.cmp(right.0))
    });
    for (index, (cause, stat)) in ranked.iter().enumerate() {
        let _ = writeln!(
            out,
            "    {{\"cause\": {}, \"sole\": {}, \"affected\": {}, \"example\": {}}}{}",
            quote(cause),
            stat.sole,
            stat.affected,
            quote(&stat.example),
            if index + 1 == ranked.len() { "" } else { "," }
        );
    }
    out.push_str("  ],\n  \"blocked_functions_unit\": ");
    out.push_str(&quote(
        "one record per blocked function: the library, the symbol, the symbol's address in the \
         library image, and every cause the report attributes to the refusal. A record is the \
         identity of the refusal, so a set of blocked functions can be named and re-measured \
         after the row that counted them has changed",
    ));
    out.push_str(",\n  \"blocked_functions_without_cause\": ");
    out.push_str(
        &report
            .blocked_functions
            .iter()
            .filter(|record| record.is_unattributed())
            .count()
            .to_string(),
    );
    out.push_str(",\n  \"blocked_functions_without_attributed_cause\": ");
    out.push_str(&report.unattributed.len().to_string());
    out.push_str(",\n  \"blocked_functions_without_attributed_cause_examples\": [");
    for (index, example) in report.unattributed.iter().take(20).enumerate() {
        out.push_str(&quote(example));
        if index + 1 < report.unattributed.len().min(20) {
            out.push_str(", ");
        }
    }
    out.push_str("],\n  \"blocked_functions\": ");
    out.push_str(&json_array(&report.blocked_functions));
    out.push_str(",\n  \"greedy\": [\n");
    for (index, step) in report.steps.iter().enumerate() {
        let causes: Vec<String> = step.causes.iter().map(|cause| quote(cause)).collect();
        let _ = writeln!(
            out,
            "    {{\"step\": {}, \"causes\": [{}], \"added\": {}, \"lowered_after\": {}}}{}",
            index + 1,
            causes.join(", "),
            step.added,
            step.lowered_after,
            if index + 1 == report.steps.len() {
                ""
            } else {
                ","
            }
        );
    }
    out.push_str("  ],\n  \"disagreements\": [");
    for (index, line) in report.disagreements.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        out.push_str(&quote(line));
    }
    out.push_str("],\n  \"skipped\": [");
    for (index, line) in report.skipped.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        out.push_str(&quote(line));
    }
    out.push_str("]\n}\n");
    if let Err(error) = std::fs::write(path, out) {
        eprintln!("cannot write {}: {error}", path.display());
    }
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other if (other as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", other as u32);
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn percent(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        100.0 * part as f64 / whole as f64
    }
}

// ---------------------------------------------------------------------------
// Self test
// ---------------------------------------------------------------------------

/// A synthetic image: one function with two blockers, one with a single
/// blocker, and one that lowers. Used by `--self-test` and by the unit tests.
fn synthetic() -> LibraryImage {
    let mut bytes = Vec::new();
    let mut functions = Vec::new();
    // cbz x0, +8; sxtw x2, w20; br x0 — both blockers reachable, neither behind
    // the other, which is what a two-blocker function looks like in real code.
    let two_blockers: [u32; 3] = [0xb400_0040, 0x9340_7e82, 0xd61f_0000];
    // add x0, x1, x2; sxtw x2, w20; ret
    let one_blocker: [u32; 3] = [0x8b02_0020, 0x9340_7e82, RET];
    // add x0, x1, x2; ret
    let lowers: [u32; 2] = [0x8b02_0020, RET];
    for (name, words) in [
        ("two_blockers", &two_blockers[..]),
        ("one_blocker", &one_blocker[..]),
        ("lowers", &lowers[..]),
    ] {
        let offset = bytes.len();
        for word in words {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        functions.push(FunctionRow {
            name: name.to_owned(),
            address: offset as u64,
            offset,
            size: words.len() * 4,
        });
    }
    LibraryImage {
        name: "synthetic.so".to_owned(),
        package: "self test".to_owned(),
        deb_sha256: String::new(),
        bytes,
        functions,
        slots: Vec::new(),
    }
}

/// A synthetic image with a caller and the function it calls: the shape the
/// unit exists for. Used by the tests that check a call into another body is
/// measured as lowered instead of counted as a blocker.
fn caller_and_callee() -> LibraryImage {
    let mut bytes = Vec::new();
    let mut functions = Vec::new();
    // stp x29, x30, [sp, #-16]!; bl +16 -> the callee; add x0, x0, #1;
    // ldp x29, x30, [sp], #16; ret
    let caller: [u32; 5] = [0xa9bf_7bfd, 0x9400_0004, 0x9100_0400, 0xa8c1_7bfd, RET];
    // movz x0, #123; ret
    let callee: [u32; 2] = [0xd280_0f60, RET];
    for (name, words) in [("caller", &caller[..]), ("callee", &callee[..])] {
        let offset = bytes.len();
        for word in words {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        functions.push(FunctionRow {
            name: name.to_owned(),
            address: offset as u64,
            offset,
            size: words.len() * 4,
        });
    }
    LibraryImage {
        name: "calls.so".to_owned(),
        package: "self test".to_owned(),
        deb_sha256: String::new(),
        bytes,
        functions,
        slots: Vec::new(),
    }
}

fn self_test() {
    let report = analyse(
        &[synthetic()],
        10,
        false,
        true,
        None,
        translation_core::Options::default(),
    );
    assert_eq!(report.total_functions, 3, "three synthetic functions");
    assert_eq!(report.total_lowered, 1, "one of them lowers");
    let svc = &report.causes[CAUSE_BITFIELD];
    assert_eq!(svc.affected, 2, "the system call appears in two functions");
    assert_eq!(
        svc.sole, 1,
        "the system call is the sole cause in exactly one function"
    );
    let indirect = &report.causes[CAUSE_INDIRECT];
    assert_eq!(indirect.affected, 1);
    assert_eq!(
        indirect.sole, 0,
        "the indirect branch is behind a system call, so it unlocks nothing alone"
    );
    assert_eq!(report.steps[0].causes, vec![CAUSE_BITFIELD.to_owned()]);
    assert_eq!(report.steps[0].added, 1);

    // The call fixture: the caller is refused on its own and lowers with the
    // callee in the unit, so the call is not a cause.
    let calls = analyse(
        &[caller_and_callee()],
        10,
        false,
        true,
        None,
        translation_core::Options::default(),
    );
    assert_eq!(
        calls.total_functions, 2,
        "a caller and the function it calls"
    );
    assert_eq!(calls.total_lowered, 2, "both lower as one unit");
    assert!(
        !calls.causes.contains_key(CAUSE_CALL_OUTSIDE),
        "a call into a body the unit contains is not a cause"
    );
    println!(
        "self test passed: two-blocker function counted no sole cause, and a call into a body the unit contains is not one either"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_blocked_function_has_a_record_with_its_identity_and_cause_set() {
        let report = analyse(
            &[synthetic()],
            10,
            false,
            true,
            None,
            translation_core::Options::default(),
        );
        assert_eq!(
            report.total_functions - report.total_lowered,
            2,
            "two of the three synthetic functions are blocked"
        );
        assert_eq!(
            report.blocked_functions.len(),
            2,
            "one record per blocked function, not one per cause"
        );
        for record in &report.blocked_functions {
            assert!(!record.library().is_empty(), "a record names its library");
            assert!(!record.symbol().is_empty(), "a record names its symbol");
            assert!(!record.causes().is_empty(), "a record carries its causes");
        }
        let two = report
            .blocked_functions
            .iter()
            .find(|record| record.symbol() == "two_blockers")
            .expect("the two-cause function is recorded");
        assert_eq!(two.causes().len(), 2, "both causes, not only the first");
        assert_eq!(two.offset(), 0, "the record carries the symbol's address");
    }

    #[test]
    fn the_json_carries_the_records_and_the_reduction_round_trips_them() {
        let report = analyse(
            &[synthetic()],
            10,
            false,
            true,
            None,
            translation_core::Options::default(),
        );
        let json_path = std::env::temp_dir().join("barzek-real-coverage-records.json");
        write_json(&report, &json_path);
        let json = std::fs::read_to_string(&json_path).expect("the report was written");
        assert!(json.contains("\"blocked_functions\": ["), "{json}");
        for record in &report.blocked_functions {
            assert!(
                json.contains(record.to_json().trim()),
                "the record is missing from the JSON: {}",
                record.to_json()
            );
        }

        // The corpus is measured library by library through the reduced form, so
        // the identity has to survive that round trip or the report from a
        // merged run would name nothing.
        let reduced_path = std::env::temp_dir().join("barzek-real-coverage-records.tsv");
        write_reduced(
            &reduce(
                &[synthetic()],
                false,
                true,
                None,
                translation_core::Options::default(),
            ),
            &reduced_path,
        );
        let merged = merge_reduced(&[reduced_path.to_str().expect("a path")]);
        assert_eq!(
            merged.blocked_functions, report.blocked_functions,
            "the records survive the reduction unchanged"
        );
    }

    #[test]
    fn a_blocked_function_with_no_cause_does_not_count_as_unlocked() {
        // If an empty set reached the order, every candidate would appear to
        // unlock it, and the report would credit a fix with a function it cannot
        // possibly lower.
        let blocked: Vec<BTreeSet<String>> = vec![
            BTreeSet::new(),
            ["a cause".to_owned()].into_iter().collect(),
        ];
        let steps = greedy(&blocked, 10);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].causes, vec!["a cause".to_owned()]);
        assert_eq!(
            steps[0].added, 1,
            "the unattributed function is not unlocked by fixing the cause"
        );
    }

    #[test]
    fn two_blocker_function_contributes_no_sole_cause() {
        let report = analyse(
            &[synthetic()],
            10,
            false,
            true,
            None,
            translation_core::Options::default(),
        );
        assert_eq!(report.total_functions, 3);
        assert_eq!(report.total_lowered, 1);
        assert_eq!(report.causes[CAUSE_BITFIELD].sole, 1);
        assert_eq!(report.causes[CAUSE_BITFIELD].affected, 2);
        assert_eq!(report.causes[CAUSE_INDIRECT].sole, 0);
        assert_eq!(report.causes[CAUSE_INDIRECT].affected, 1);
        assert!(
            report.disagreements.is_empty(),
            "{:?}",
            report.disagreements
        );
    }

    /// The caller alone cannot be translated, because its `bl` leaves the body.
    /// This is the state the harness was in before the unit existed, and it is
    /// asserted so the test below cannot pass for the wrong reason.
    #[test]
    fn the_caller_alone_is_refused() {
        let library = caller_and_callee();
        let caller = &library.functions[0];
        let code = &library.bytes[caller.offset..caller.offset + caller.size];
        let verdict = TranslatorBackend::new().translate(&TranslationRequest {
            code,
            guest_address: caller.address,
        });
        assert!(
            verdict.is_err(),
            "a body whose `bl` leaves it is expected to be refused on its own"
        );
    }

    /// With the callee in the unit, the same caller lowers, and the call is not
    /// reported as a cause.
    #[test]
    fn a_caller_with_its_callee_lowers_and_reports_no_call_cause() {
        let report = analyse(
            &[caller_and_callee()],
            10,
            false,
            true,
            None,
            translation_core::Options::default(),
        );
        assert_eq!(report.total_functions, 2);
        assert_eq!(report.total_lowered, 2, "both functions lower");
        assert!(
            !report.causes.contains_key(CAUSE_CALL_OUTSIDE),
            "the call is to a function the unit contains, so it is not a cause: {:?}",
            report.causes.keys().collect::<Vec<_>>()
        );
        assert!(
            report.disagreements.is_empty(),
            "{:?}",
            report.disagreements
        );
    }

    #[test]
    fn greedy_takes_the_sole_cause_first() {
        let report = analyse(
            &[synthetic()],
            10,
            false,
            true,
            None,
            translation_core::Options::default(),
        );
        assert_eq!(report.steps.len(), 2);
        assert_eq!(report.steps[0].causes, vec![CAUSE_BITFIELD.to_owned()]);
        assert_eq!(report.steps[0].added, 1);
        assert_eq!(report.steps[1].causes, vec![CAUSE_INDIRECT.to_owned()]);
        assert_eq!(report.steps[1].added, 1);
    }
}
