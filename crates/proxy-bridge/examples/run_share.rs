//! Measure how much of the pinned corpus the engine can enter and return from,
//! at a set of call depths.
//!
//! This is the first half of the M6b harness (`docs/RELEASE_BOUNDARY.md`, row 8):
//! the engine side. It enters every function the manifest names, at each depth
//! asked for, with one fixed input set, and records what came back. **It does
//! not compare with `qemu-aarch64` yet**, so nothing it prints is a correctness
//! share: a function that returns here has returned, not returned the right
//! answer. The output says so on its own line, and the buckets are printed
//! separately so that a reader cannot mistake one for another.
//!
//! ```text
//! cargo run --release -p proxy-bridge --example run_share -- \
//!     --manifest /tmp/corpus/libc6.manifest --depths 0,1,2
//! ```
//!
//! Depth is an input, not a constant: the unit is the function's own body plus
//! the bodies of the functions its direct `bl` instructions reach, followed that
//! far. Depth 0 is the function alone, depth 1 is the unit the coverage census
//! has always used, and the curve over the depths is what row 3 reads.
//!
//! The input set is fixed and printed with the result: eight argument registers
//! with one 4 KiB region of a known byte pattern behind the first two. It is
//! deliberately dumb - a generator that tried to be clever would be measuring
//! itself - and its weakness is the reason the third bucket exists: a function
//! this input set cannot reach is counted as not addressed by the harness rather
//! than as a pass or a failure.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use translation_core::arm64::{self, Arm64Instruction};
use translation_core::guest::code_map::code_map_from_bodies;
use translation_core::{
    EngineError, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, TranslationRuntime,
};

/// Where the harness puts a thread pointer, so a `mrs tpidr_el0` has something to
/// read. Zero is what a process does not have.
const THREAD_POINTER: u64 = 0x40_0000_9000;

/// Where the harness maps its fixed input regions.
const INPUT_BASE: u64 = 0x40_0000_0000;
/// How many bytes each input region holds.
const INPUT_SIZE: usize = 4096;
/// How many input regions there are, one per pointer argument.
///
/// Set 2 put five pointers into **one** 4 KiB region, so a function that read
/// past the object at `x0 + 0x100` was reading the object at `x0 + 0x200` - a
/// fault the harness could not tell from a correct read, and a read that could
/// never be out of bounds while the region had room. Set 3 gives each pointer
/// its own region, 64 KiB apart, zeroed, so the byte after any object is the end
/// of a mapping rather than another object.
const INPUT_REGIONS: usize = 5;
/// The stride between input regions: far enough apart that nothing reaches the
/// next one by accident.
const INPUT_STRIDE: u64 = 0x1_0000;
/// The argument registers, in AAPCS64 order, set 2.
///
/// Set 1 gave X0 and X1 pointers into the input region, X2 its length, and zeros
/// everywhere else. A zero argument is not a neutral value: a function that
/// dereferences it faults, and 51 of the 53 sampled faults faulted under qemu on
/// the same inputs, which means the set was asking for the fault. Set 2 gives
/// every register a plausible value - five pointers into the mapped region, two
/// sizes that are sizes, and a flag - so that a function which faults now is
/// doing something the engine got wrong rather than something the harness asked
/// for. Its hash is printed beside the corpus identity, because it is a different
/// population and no number crosses from set 1 to set 2.
const ARGUMENTS: [u64; 8] = [
    INPUT_BASE + 0x100,
    INPUT_BASE + INPUT_STRIDE + 0x100,
    0x40,
    INPUT_BASE + INPUT_STRIDE * 2 + 0x100,
    0x10,
    INPUT_BASE + INPUT_STRIDE * 3 + 0x100,
    1,
    INPUT_BASE + INPUT_STRIDE * 4 + 0x100,
];

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Some(manifest) = flag_value(&arguments, "--manifest") else {
        eprintln!("usage: run_share --manifest <manifest> [--depths 0,1,2]");
        std::process::exit(2);
    };
    let depths: Vec<usize> = flag_value(&arguments, "--depths")
        .map(|text| {
            text.split(',')
                .filter_map(|part| part.trim().parse().ok())
                .collect()
        })
        .unwrap_or_else(|| vec![0, 1]);
    let library = match read_manifest(Path::new(&manifest)) {
        Ok(library) => library,
        Err(message) => {
            eprintln!("run_share: {message}");
            std::process::exit(1);
        }
    };
    let index = function_index(&library);
    // Child mode: one function, one depth, one line on stdout. The parent runs
    // every function this way so that a guest instruction which kills the
    // process lands in a bucket instead of ending the measurement - the shape
    // that hid `movi vD.2s` until the corpus met `copysignf`.
    if let Some(address) = flag_value(&arguments, "--one") {
        let address = parse_number(&address).unwrap_or_else(|| {
            eprintln!("run_share: --one wants an address");
            std::process::exit(2);
        });
        let mut arguments_for_entry = ARGUMENTS;
        if let Some(list) = flag_value(&arguments, "--args") {
            for field in list.split(',') {
                if let Some((name, value)) = field.split_once('=') {
                    let register: usize = name.trim_start_matches('x').parse().unwrap_or(0);
                    if register < 8 {
                        arguments_for_entry[register] =
                            parse_number(value).unwrap_or(arguments_for_entry[register]);
                    }
                }
            }
        }
        let depth = flag_value(&arguments, "--depth")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let Some(function) = library
            .functions
            .iter()
            .find(|function| function.address == address)
        else {
            println!("no-body");
            return;
        };
        let Some(code) = body_code(function, &library) else {
            println!("no-body");
            return;
        };
        let bodies = unit_at_depth(function, code, &library, &index, depth);
        let Ok(map) = code_map_from_bodies(&bodies, &library.slots) else {
            println!("refused code map");
            return;
        };
        let mut runtime = TranslationRuntime::new(map);
        if let Some(error) = runtime.translates(address).err() {
            let alone = code_map_from_bodies(&[(address, code.to_vec())], &library.slots);
            let alone_ok =
                alone.is_ok_and(|alone| TranslationRuntime::new(alone).translates(address).is_ok());
            if !alone_ok {
                println!("refused {}", cause_of(&error));
                return;
            }
        }
        match enter(&mut runtime, address, arguments_for_entry, &[]) {
            Ok((returned, digest, region)) => println!(
                "returned x0={returned:#x} region={digest:#x} bytes={}",
                region
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            ),
            Err(reason) => println!("faulted {reason}"),
        }
        return;
    }

    let oracle = flag_value(&arguments, "--oracle");
    let loaded_path = flag_value(&arguments, "--loaded");
    let mut input_set = ARGUMENTS;
    if let Some(list) = flag_value(&arguments, "--args") {
        for field in list.split(',') {
            if let Some((name, value)) = field.split_once('=') {
                let register: usize = name.trim().trim_start_matches('x').parse().unwrap_or(0);
                if register < 8 {
                    input_set[register] = parse_number(value).unwrap_or(input_set[register]);
                }
            }
        }
    }
    let limit: usize = flag_value(&arguments, "--limit")
        .and_then(|value| value.parse().ok())
        .unwrap_or(usize::MAX);

    // The corpus identity travels with every number this prints, so a share can
    // be reproduced from the output alone.
    match oracle.as_deref() {
        Some(_) => println!(
            "harness: run-share, engine against qemu-aarch64 - the share is of the functions \n             this fixed input set reached, and it is a lower bound on correctness, not a coverage claim"
        ),
        None => println!("harness: run-share engine half (no qemu comparison)"),
    }
    println!("library: {}", library.name);
    println!("package: {}", library.package);
    println!("deb_sha256: {}", library.deb_sha256);
    println!("functions in manifest: {}", library.functions.len());
    println!(
        "translator_cache_version: {}",
        translation_core::TRANSLATOR_CACHE_VERSION
    );
    println!(
        "input set: x0={INPUT_BASE:#x} x1={:#x} x2={INPUT_SIZE} x3..x7=0, {INPUT_SIZE} bytes of pattern (i*37+11)&0xff",
        INPUT_BASE + 16
    );
    println!("oracle: none - this run did not compare with qemu-aarch64");

    // The loader's own map, which is what a real run builds: every symbol and
    // every FDE start whose body decodes to a terminator. The depth loop below
    // builds units from the manifest's symbol rows, which is the instrument's
    // unit and not the engine's - so the two are reported separately and neither
    // is called the engine's number.
    if let Some(path) = loaded_path.as_deref() {
        match loaded_map_counts(
            Path::new(path),
            &manifest,
            &library,
            &oracle,
            input_set,
            arguments.iter().any(|value| value == "--sample"),
            arguments.iter().any(|value| value == "--faults-only"),
        ) {
            Ok(()) => {}
            Err(message) => println!("loaded map: {message}"),
        }
        return;
    }

    for depth in depths {
        let mut tally = Tally::default();
        let started = std::time::Instant::now();
        for function in library.functions.iter().take(limit) {
            let Some(code) = body_code(function, &library) else {
                tally.no_body += 1;
                continue;
            };
            let bodies = unit_at_depth(function, code, &library, &index, depth);
            let map = match code_map_from_bodies(&bodies, &library.slots) {
                Ok(map) => map,
                Err(error) => {
                    *tally
                        .refused
                        .entry(format!("code map: {error}"))
                        .or_default() += 1;
                    continue;
                }
            };
            tally.bodies += bodies.len();
            if bodies.len() > 1 {
                tally.multi_body_units += 1;
            }
            let runtime = TranslationRuntime::new(map);
            let mut refusal = runtime.translates(function.address).err();
            // The census offers a function twice - as a body of its own and as a
            // unit with its callees - and counts it lowered when either is
            // accepted. This does the same, so the two instruments agree on what
            // "lowered" means.
            if refusal.is_some() {
                let alone =
                    code_map_from_bodies(&[(function.address, code.to_vec())], &library.slots);
                if let Ok(alone) = alone
                    && TranslationRuntime::new(alone)
                        .translates(function.address)
                        .is_ok()
                {
                    refusal = None;
                }
            }
            if let Some(error) = refusal {
                *tally.refused.entry(cause_of(&error)).or_default() += 1;
                continue;
            }
            tally.lowered += 1;
            // Entered in a child process: a guest instruction that kills the
            // process is a bucket here, not the end of the run. The child prints
            // one line and exits; a signal is the crash bucket.
            match run_in_a_child(&manifest, function.address, depth) {
                ChildOutcome::Returned {
                    returned,
                    region,
                    bytes,
                } => {
                    tally.returned += 1;
                    *tally.returned_digests.entry(region).or_default() += 1;
                    if let Some(script) = oracle.as_deref() {
                        // The outcome rather than the answer, so the reason the
                        // oracle gave no answer is kept instead of counted away.
                        match oracle_outcome(script, &manifest, function.address, depth) {
                            OracleOutcome::Returned(reference_x0, reference_region, _)
                                if same_answer(
                                    returned,
                                    region,
                                    reference_x0,
                                    reference_region,
                                    library.bytes.len() as u64,
                                ) =>
                            {
                                tally.matched += 1
                            }
                            OracleOutcome::Returned(
                                reference_x0,
                                _reference_region,
                                reference_bytes,
                            ) => {
                                tally.mismatched += 1;
                                if tally.mismatch_names.len() < 6 {
                                    tally.mismatch_names.push(format!(
                                        "{}: x0 engine {returned:#x} qemu {reference_x0:#x}, {}",
                                        function.name,
                                        first_difference(&bytes, &reference_bytes)
                                    ));
                                }
                            }
                            OracleOutcome::NoAnswer(reason) => {
                                tally.not_addressable += 1;
                                if tally.not_addressable_names.len() < 40 {
                                    tally.not_addressable_names.push(format!(
                                        "{} at {:#x}: {reason}",
                                        function.name, function.address
                                    ));
                                }
                                *tally
                                    .not_addressable_reasons
                                    .entry(reason.chars().take(160).collect())
                                    .or_default() += 1;
                            }
                            OracleOutcome::Unavailable => {
                                tally.not_addressable += 1;
                                if tally.not_addressable_names.len() < 40 {
                                    tally.not_addressable_names.push(format!(
                                        "{} at {:#x}: the oracle did not run",
                                        function.name, function.address
                                    ));
                                }
                                *tally
                                    .not_addressable_reasons
                                    .entry("the oracle did not run".to_owned())
                                    .or_default() += 1;
                            }
                        }
                    }
                }
                ChildOutcome::Faulted(reason) => {
                    tally.faulted += 1;
                    *tally.faulted_reasons.entry(reason).or_default() += 1;
                }
                ChildOutcome::Crashed(signal) => {
                    tally.crashed += 1;
                    *tally.crashed_examples.entry(signal.clone()).or_default() += 1;
                    if tally.crash_names.len() < 10 {
                        tally
                            .crash_names
                            .push(format!("{} ({signal})", function.name));
                    }
                }
            }
        }
        println!("\ndepth {depth}:");
        println!(
            "  functions offered: {} of {} (limit {limit})",
            library.functions.len().min(limit),
            library.functions.len()
        );
        println!("  elapsed: {:.1}s", started.elapsed().as_secs_f64());
        println!("  lowered: {}", tally.lowered);
        println!("  refused: {}", tally.refused.values().sum::<usize>());
        for (cause, count) in &tally.refused {
            println!("    {count:5}  {cause}");
        }
        println!("  no body to offer: {}", tally.no_body);
        println!("  entered and returned: {}", tally.returned);
        println!("  entered and faulted: {}", tally.faulted);
        if oracle.is_some() {
            // The four counts are not a partition of a fixed corpus: a function
            // only reaches the comparison if it got far enough to be entered, so
            // as the faulted bucket shrinks the addressable pool grows and the
            // matched count can fall while the engine gets better.
            println!(
                "  the pool below is conditional on the faulted bucket: functions that did not \
                 enter are not counted in it, so these counts are not a partition of the corpus \
                 and a smaller matched count is not necessarily a regression"
            );
            println!("  matched qemu: {}", tally.matched);
            println!("  mismatched qemu: {}", tally.mismatched);
            for name in &tally.mismatch_names {
                println!("    {name}");
            }
            println!(
                "  not addressable by the harness (qemu gave no answer): {}",
                tally.not_addressable
            );
            for (reason, count) in &tally.not_addressable_reasons {
                println!("    {count:5}  {reason}");
            }
            if !tally.not_addressable_names.is_empty() {
                println!("    first: {}", tally.not_addressable_names.join(", "));
            }
        }
        println!(
            "  killed the process (a guest write outside its own space): {}",
            tally.crashed
        );
        for (signal, count) in &tally.crashed_examples {
            println!("    {count:5}  {signal}");
        }
        if !tally.crash_names.is_empty() {
            println!("    first: {}", tally.crash_names.join(", "));
        }
        // Print every fault class, not the top five: the corpus report has to
        // attribute all of the losses, and a truncated list leaves a residual it
        // can only call unclassified. Ordering is the map's, so it is stable.
        for (reason, count) in tally.faulted_reasons.iter() {
            println!("    {count:5}  {reason}");
        }
        println!(
            "  bodies offered: {} across {} units, {} with more than one",
            tally.bodies,
            library.functions.len().min(limit),
            tally.multi_body_units
        );
        println!(
            "  distinct (x0, memory) results among the returned: {}",
            tally.returned_digests.len()
        );
    }
}

/// One depth's counts, kept apart so no two of them can be added by accident.
#[derive(Default)]
struct Tally {
    lowered: usize,
    returned: usize,
    faulted: usize,
    no_body: usize,
    crashed: usize,
    crashed_examples: BTreeMap<String, usize>,
    crash_names: Vec<String>,
    matched: usize,
    mismatched: usize,
    not_addressable: usize,
    /// Why the oracle gave no answer, so a run-to-run difference can be read
    /// instead of guessed at: a timeout at the margin and a qemu that refused
    /// the image look identical when only the count is kept.
    not_addressable_reasons: BTreeMap<String, usize>,
    /// The first few functions the oracle would not answer for, by name, so two
    /// runs at one head can be diffed per function rather than by total. A
    /// count that moves between runs cannot say which functions moved.
    not_addressable_names: Vec<String>,
    mismatch_names: Vec<String>,
    refused: BTreeMap<String, usize>,
    faulted_reasons: BTreeMap<String, usize>,
    returned_digests: BTreeMap<u64, usize>,
    bodies: usize,
    multi_body_units: usize,
}

/// A function row from the manifest.
struct FunctionRow {
    /// Kept so a refusal can name the function it belongs to; the census prints
    /// names, and a share without names cannot be checked against the report.
    #[allow(dead_code)]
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
    slots: Vec<(u64, u64)>,
}

/// Read the TSV manifest `scripts/blocker-report.py` writes.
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
                let address =
                    parse_number(address).ok_or_else(|| format!("bad address: {line}"))?;
                let offset = parse_number(offset).ok_or_else(|| format!("bad offset: {line}"))?;
                let size = parse_number(size).ok_or_else(|| format!("bad size: {line}"))?;
                raw.push((symbol.to_string(), address, offset as usize, size as usize));
            }
            ["slot", place, value, ..] => {
                let place = parse_number(place).ok_or_else(|| format!("bad slot: {line}"))?;
                let value = parse_number(value).ok_or_else(|| format!("bad slot value: {line}"))?;
                slots.push((place, value));
            }
            _ => return Err(format!("unrecognised manifest line: {line}")),
        }
    }
    let image_path = image_path.ok_or_else(|| "manifest has no image line".to_owned())?;
    let bytes = std::fs::read(&image_path).map_err(|error| error.to_string())?;
    Ok(LibraryImage {
        name,
        package,
        deb_sha256,
        bytes,
        functions: raw
            .into_iter()
            .map(|(name, address, offset, size)| FunctionRow {
                name,
                address,
                offset,
                size,
            })
            .collect(),
        slots,
    })
}

fn parse_number(text: &str) -> Option<u64> {
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

fn flag_value(arguments: &[String], name: &str) -> Option<String> {
    let index = arguments.iter().position(|value| value == name)?;
    arguments.get(index + 1).cloned()
}

/// The whole-instruction bytes of one function, or `None` when the row does not
/// describe a body the translator could be given.
fn body_code<'a>(function: &FunctionRow, library: &'a LibraryImage) -> Option<&'a [u8]> {
    let end = function.offset.checked_add(function.size)?;
    let code = library.bytes.get(function.offset..end)?;
    if code.is_empty() || !code.len().is_multiple_of(4) {
        return None;
    }
    Some(code)
}

/// Address to function index, so a `bl` target resolves without a scan.
fn function_index(library: &LibraryImage) -> BTreeMap<u64, usize> {
    let mut index = BTreeMap::new();
    for (position, function) in library.functions.iter().enumerate() {
        index.entry(function.address).or_insert(position);
    }
    index
}

/// The functions a direct `bl` in this code targets, in the same library.
fn call_targets(code: &[u8], address: u64, index: &BTreeMap<u64, usize>) -> Vec<usize> {
    let mut targets = Vec::new();
    for (position, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
        let word = u32::from_le_bytes(*chunk);
        let Ok(Arm64Instruction::BranchLink { displacement }) = arm64::decode(word, position * 4)
        else {
            continue;
        };
        let target = address as i64 + (position as i64) * 4 + displacement;
        if target < 0 {
            continue;
        }
        let Some(&callee) = index.get(&(target as u64)) else {
            continue;
        };
        if !targets.contains(&callee) {
            targets.push(callee);
        }
    }
    targets
}

/// The unit at one depth: the function's body, then the bodies its direct calls
/// reach, followed `depth` times.
///
/// Depth 0 is the function alone. Depth 1 is the unit the coverage census uses.
/// A function reached at a shallower depth is not offered twice.
fn unit_at_depth<'a>(
    function: &FunctionRow,
    code: &'a [u8],
    library: &'a LibraryImage,
    index: &BTreeMap<u64, usize>,
    depth: usize,
) -> Vec<(u64, Vec<u8>)> {
    let mut bodies: Vec<(u64, Vec<u8>)> = vec![(function.address, code.to_vec())];
    let mut seen: BTreeSet<u64> = BTreeSet::from([function.address]);
    let mut frontier: Vec<usize> = call_targets(code, function.address, index);
    for _ in 0..depth {
        let mut next: Vec<usize> = Vec::new();
        for callee in frontier {
            let row = &library.functions[callee];
            if !seen.insert(row.address) {
                continue;
            }
            let Some(callee_code) = body_code(row, library) else {
                continue;
            };
            bodies.push((row.address, callee_code.to_vec()));
            next.extend(call_targets(callee_code, row.address, index));
        }
        frontier = next;
        if frontier.is_empty() {
            break;
        }
    }
    bodies
}

/// Count what the loader's own code map does with the same functions.
///
/// The manifest addresses are the object's own vaddrs; a loaded library sits at a
/// base the loader chose, so the function is found by name rather than by
/// address.
fn loaded_map_counts(
    path: &Path,
    manifest: &str,
    library: &LibraryImage,
    oracle: &Option<String>,
    input_set: [u64; 8],
    sampling: bool,
    faults_only: bool,
) -> Result<(), String> {
    use translation_core::guest::code_map::code_map_for;
    use translation_core::guest::elf::LibrarySet;

    // The set, not the object alone: libc imports 23 symbols from the dynamic
    // loader, and the loader is beside it in the extracted package.
    let directory = path.parent().unwrap_or(Path::new("."));
    let mut set = LibrarySet::load(path, directory).map_err(|error| format!("{error}"))?;
    set.resolve_ifuncs()
        .map_err(|error| format!("ifuncs: {error}"))?;
    let loaded = set.root();
    let map = code_map_for(loaded).map_err(|error| format!("{error}"))?;
    let mut runtime = TranslationRuntime::new(map);
    let mut memory = GuestMemory::new().map_err(|error| format!("guest memory: {error}"))?;
    // The guest has to be able to read its own library: a function that loads a
    // constant through its own address, or reads a global, finds the bytes only
    // if the object is mapped. Leaving this out made every such read a fault
    // against an address that is inside the image in a real process.
    for object in set.objects() {
        object
            .map_into(&mut memory)
            .map_err(|error| format!("mapping {object:?}: {error}"))?;
    }
    for index in 0..INPUT_REGIONS as u64 {
        memory
            .map_zeroed(INPUT_BASE + index * INPUT_STRIDE, INPUT_SIZE)
            .map_err(|error| format!("mapping input region {index}: {error}"))?;
    }
    memory
        .map_zeroed(THREAD_POINTER, 4096)
        .map_err(|error| format!("mapping the thread pointer region: {error}"))?;

    println!(
        "input set hash: {:016x} (x0..x7 {:?}, region {INPUT_SIZE} bytes)",
        fnv_of_input_set(&input_set),
        input_set
    );

    println!("\nunit: the loader's own map (every symbol and every FDE start)");
    let mut lowered = 0;
    let mut refused: BTreeMap<String, usize> = BTreeMap::new();
    let mut returned = 0;
    let mut faulted = 0;
    let mut matched = 0;
    let mut mismatched = 0;
    let mut not_addressable = 0;
    let mut missing = 0;
    let mut mismatch_names: Vec<String> = Vec::new();
    if let Some(script) = oracle.as_deref() {
        let probe = library
            .functions
            .first()
            .map(|function| function.address)
            .unwrap_or(0);
        if let OracleOutcome::Unavailable = oracle_outcome(script, manifest, probe, 0) {
            return Err(format!(
                "the oracle {script} did not answer a known function at {probe:#x}: \
                 refusing to measure, because a missing oracle and an agreeing corpus \
                 look the same in the output"
            ));
        }
    }
    let mut fault_reasons: BTreeMap<String, usize> = BTreeMap::new();
    let mut examples: Vec<String> = Vec::new();
    let mut qemu_faulted_too = 0;
    let mut qemu_returned = 0;
    let mut qemu_silent = 0;
    let mut sampled_faults = 0;
    let mut qemu_fault_examples: Vec<String> = Vec::new();
    let mut ours: Vec<String> = Vec::new();
    for function in &library.functions {
        let Ok(symbol) = loaded.symbol(&function.name) else {
            missing += 1;
            continue;
        };
        match runtime.translates(symbol.address) {
            Ok(()) => lowered += 1,
            Err(error) => {
                *refused.entry(cause_of(&error)).or_default() += 1;
                continue;
            }
        }
        let objects: Vec<&translation_core::guest::elf::LoadedLibrary> =
            set.objects().iter().collect();
        match enter(&mut runtime, symbol.address, input_set, &objects) {
            Ok((answer, region, _bytes)) => {
                returned += 1;
                if let Some(script) = oracle.as_deref()
                    && !sampling
                    && !faults_only
                {
                    match oracle_answer(script, manifest, function.address, 0) {
                        Some((reference_x0, reference_region, reference_bytes)) => {
                            if same_answer(
                                answer,
                                region,
                                reference_x0,
                                reference_region,
                                library.bytes.len() as u64,
                            ) {
                                matched += 1;
                            } else {
                                mismatched += 1;
                                if mismatch_names.len() < 6 {
                                    mismatch_names.push(format!(
                                        "{}: x0 engine {answer:#x} qemu {reference_x0:#x}, {}",
                                        function.name,
                                        first_difference(&_bytes, &reference_bytes)
                                    ));
                                }
                            }
                        }
                        None => not_addressable += 1,
                    }
                }
            }
            Err(reason) => {
                faulted += 1;
                if examples.len() < 5 {
                    examples.push(format!("{}: {reason}", function.name));
                }
                let key = classify_fault(&reason);
                *fault_reasons.entry(key).or_default() += 1;
                if let Some(script) = oracle.as_deref()
                    && (!sampling || sampled(function.address))
                {
                    sampled_faults += 1;
                    match oracle_outcome(script, manifest, function.address, 0) {
                        OracleOutcome::NoAnswer(reason) => {
                            qemu_faulted_too += 1;
                            if qemu_fault_examples.len() < 5 {
                                qemu_fault_examples.push(format!("{}: {reason}", function.name));
                            }
                        }
                        OracleOutcome::Returned(..) => {
                            qemu_returned += 1;
                            if ours.len() < 20 {
                                ours.push(format!("{}: {reason}", function.name));
                            }
                        }
                        OracleOutcome::Unavailable => qemu_silent += 1,
                    }
                }
            }
        }
    }
    println!("  functions in manifest: {}", library.functions.len());
    println!("  not named by the loaded object: {missing}");
    println!("  lowered: {lowered}");
    println!("  refused: {}", refused.values().sum::<usize>());
    for (cause, count) in &refused {
        println!("    {count:5}  {cause}");
    }
    println!("  entered and returned: {returned}");
    println!("  entered and faulted: {faulted}");
    let mut reasons: Vec<(&String, &usize)> = fault_reasons.iter().collect();
    reasons.sort_by(|left, right| right.1.cmp(left.1));
    for (reason, count) in reasons.iter().take(12) {
        println!("    {count:5}  {reason}");
    }
    for example in &examples {
        println!("    e.g. {example}");
    }
    if oracle.is_some() {
        println!("  matched qemu: {matched}");
        println!("  mismatched qemu: {mismatched}");
        for name in &mismatch_names {
            println!("    {name}");
        }
        println!("  not addressable by the harness: {not_addressable}");
        println!("  sampled faults (address hash mod {SAMPLE_MOD} == 0): {sampled_faults}");
        println!("  of the faulted, qemu faulted too: {qemu_faulted_too}");
        println!("  of the faulted, qemu returned: {qemu_returned}");
        println!("  of the faulted, qemu gave no answer: {qemu_silent}");
        for example in &qemu_fault_examples {
            println!("    qemu also: {example}");
        }
        for name in &ours {
            println!("    ours (qemu returned): {name}");
        }
    }
    Ok(())
}

/// Group a fault by what killed it rather than by which function it killed: the
/// class of address a memory fault touched, or the refusal it carried. A list of
/// function names is not a breakdown.
fn classify_fault(reason: &str) -> String {
    // The producer line is a diagnosis, not a class: it carries an address and a
    // register name, and left in the key it would split one fault class into one
    // row per function.
    let reason = reason.split(" |producer: ").next().unwrap_or(reason);
    let Some(rest) = reason.strip_prefix("fault on a guest memory access at ") else {
        if reason.contains("raised an exception") {
            return "the guest raised an exception (an svc, which the engine surfaces rather than issues)".to_owned();
        }
        if let Some((head, _)) = reason.split_once(" was refused: ") {
            return format!(
                "a callee was refused ({})",
                head.split_whitespace().next().unwrap_or("")
            );
        }
        return reason.to_owned();
    };
    // The caller attaches where the address falls against the regions the guest
    // was actually given, in square brackets: arithmetic against the map, not a
    // judgement about what the function meant to do.
    if let Some((_, class)) = rest.split_once('[')
        && let Some((class, _)) = class.split_once(']')
    {
        return format!("a guest memory access {class}");
    }
    // The reason reads `... at 0xADDR, at 0xPC`; the comma is part of the text.
    let text = rest.split_whitespace().next().unwrap_or("");
    let text = text.trim_end_matches(',');
    let parsed = u64::from_str_radix(text.trim_start_matches("0x"), 16);
    let Ok(address) = parsed else {
        // A parser that cannot parse must fail, not default: a failed parse
        // counted as zero produced 1,597 null pointers out of a comma.
        return "a guest memory access whose address did not parse (a harness parser failure, not a fault class)".to_owned();
    };
    format!("a guest memory access at {address:#x}, with no region class attached")
}

/// A stable hash of the input set, so the arguments are pinned with the corpus
/// rather than remembered.
fn fnv_of_input_set(input_set: &[u64; 8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for value in input_set
        .iter()
        .chain(std::iter::once(&(INPUT_SIZE as u64)))
    {
        for byte in value.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

/// Where an address falls against the regions the guest was given. Pure
/// arithmetic over the spans, so it needs no argument about intent.
fn where_the_address_falls(address: u64, spans: &[(u64, u64)]) -> String {
    if address == 0 {
        return "at address 0x0".to_owned();
    }
    if address < 0x1000 {
        return "below the first page".to_owned();
    }
    if (INPUT_BASE..INPUT_BASE + INPUT_STRIDE * INPUT_REGIONS as u64).contains(&address) {
        return "inside an input region".to_owned();
    }
    if (THREAD_POINTER..THREAD_POINTER + 4096).contains(&address) {
        return "inside the thread pointer's page".to_owned();
    }
    if spans
        .iter()
        .any(|(start, end)| address >= *start && address < *end)
    {
        return "inside a region the guest was given".to_owned();
    }
    "in none of the regions the guest was given".to_owned()
}

/// The reason line, with the producer appended after a separator the fault
/// classifier ignores, so a diagnosis never becomes a fault class of its own.
fn fault_reason(
    address: Option<u64>,
    pc: Option<u64>,
    class: Option<String>,
    diagnosis: &Producer,
) -> String {
    let kind = diagnosis.kind;
    let detail = &diagnosis.detail;
    match (address, pc, class) {
        (Some(address), Some(pc), Some(class)) => format!(
            "fault on a guest memory access at {address:#x}, at {pc:#x} [{class}; {kind}] |producer: {detail}"
        ),
        (Some(address), None, Some(class)) => format!(
            "fault on a guest memory access at {address:#x} [{class}; {kind}] |producer: {detail}"
        ),
        _ => format!("fault on a guest memory access [{kind}] |producer: {detail}"),
    }
}

/// What the report can say about who produced the address a fault used.
struct Producer {
    /// The base register this run's ring could not speak about, when the
    /// register that faulted was not the watched one.
    unwatched: Option<u8>,
    /// A coarse kind for the class the fault belongs to, so a fault inside a
    /// region and one outside are counted in the same terms.
    kind: &'static str,
    /// The sentence a reader follows: which register, what it held, and which
    /// instruction last wrote it.
    detail: String,
}

/// Name the register that held the faulting address, what it held, and the most
/// recent recorded write to it - or say plainly that nothing was recorded.
fn producer_of(
    runtime: &TranslationRuntime,
    memory: &GuestMemory,
    context: &GuestContext,
    pc: Option<u64>,
) -> Producer {
    let Some(pc) = pc else {
        return Producer {
            unwatched: None,
            kind: "the fault recorded no instruction address",
            detail: "the fault recorded no instruction address, so no base register can be named"
                .to_owned(),
        };
    };
    let Ok(word) = memory.read_width(pc, 4) else {
        return Producer {
            unwatched: None,
            kind: "the faulting instruction could not be read",
            detail: format!(
                "the word at {pc:#x} could not be read, so the base register is unknown"
            ),
        };
    };
    let word = word as u32;
    let Some(register) = base_register_of(word) else {
        return Producer {
            unwatched: None,
            kind: "the faulting instruction names no base register",
            detail: format!(
                "the instruction at {pc:#x} is {word:#010x}, not a load or store register form, so it names no base register"
            ),
        };
    };
    let (name, held) = if register == 31 {
        ("sp".to_owned(), context.sp)
    } else {
        (
            format!("x{register}"),
            context.registers[usize::from(register)],
        )
    };
    let head = format!("the instruction at {pc:#x} is {word:#010x}, base {name} = {held:#x}");
    let watched = runtime.watched_register();
    if watched != Some(register) {
        let watching = match watched {
            Some(other) => format!("x{other}"),
            None => "no register".to_owned(),
        };
        return Producer {
            unwatched: Some(register),
            kind: "the ring was watching another register",
            detail: format!("{head}; the ring was watching {watching}, not {name}"),
        };
    }
    let history = memory.register_history();
    let Some((writer_pc, value)) = history.last().copied() else {
        // A finding, not silence: the ring was watching this register and holds
        // no write to it, so nothing the engine translated is known to have put
        // the address in it.
        return Producer {
            unwatched: None,
            kind: "no write to the base register was recorded",
            detail: format!(
                "{head}; the ring watched {name} and recorded no write to it before the fault, so no instruction in the translated path is known to have produced {held:#x}"
            ),
        };
    };
    let (kind, what) = match memory.read_width(writer_pc, 4) {
        Ok(word) => describe_writer(word as u32),
        Err(_) => (
            "the base register's writer could not be read",
            format!("the instruction at {writer_pc:#x} could not be read"),
        ),
    };
    Producer {
        unwatched: None,
        kind,
        detail: format!(
            "{head}; the newest write to {name} left {value:#x}, from the instruction at {writer_pc:#x}, which is {what}"
        ),
    }
}

/// The base register of a load or store register form, or `None` when the word
/// is not one. Every form in that group takes `Rn` from bits 9..5.
fn base_register_of(word: u32) -> Option<u8> {
    if (word >> 27) & 0b111 != 0b111 {
        return None;
    }
    Some(((word >> 5) & 0x1f) as u8)
}

/// What a writing instruction did, in the coarse terms the report counts.
fn describe_writer(word: u32) -> (&'static str, String) {
    if let Some(register) = base_register_of(word) {
        let load = (word >> 22) & 1 == 1;
        return (
            if load {
                "the base register's writer loaded the value"
            } else {
                "the base register's writer stored, so the value it left is not the address"
            },
            format!(
                "a {} through x{register} ({word:#010x})",
                if load { "load" } else { "store" }
            ),
        );
    }
    if word & 0x9f00_0000 == 0x9000_0000 {
        return (
            "the base register's writer computed the value",
            format!("an adrp, which computes a page address ({word:#010x})"),
        );
    }
    if matches!(word & 0x1f00_0000, 0x1100_0000 | 0x5100_0000) {
        return (
            "the base register's writer computed the value",
            format!("an add or subtract immediate ({word:#010x})"),
        );
    }
    if matches!(word & 0x7f80_0000, 0x5280_0000 | 0x7280_0000) {
        return (
            "the base register's writer computed the value",
            format!("a move-wide immediate ({word:#010x})"),
        );
    }
    (
        "the base register's writer could not be classified",
        format!("{word:#010x}, which this instrument does not classify"),
    )
}

/// What one child process reported.
enum ChildOutcome {
    Returned {
        returned: u64,
        region: u64,
        bytes: Vec<u8>,
    },
    Faulted(String),
    Crashed(String),
}

/// Run one function in a child of this process and read its one-line answer.
fn run_in_a_child(manifest: &str, address: u64, depth: usize) -> ChildOutcome {
    let Ok(executable) = std::env::current_exe() else {
        return ChildOutcome::Faulted("the harness cannot find itself".to_owned());
    };
    let output = std::process::Command::new(executable)
        .arg("--manifest")
        .arg(manifest)
        .arg("--one")
        .arg(format!("{address:#x}"))
        .arg("--depth")
        .arg(depth.to_string())
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => return ChildOutcome::Faulted(format!("child did not start: {error}")),
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next().unwrap_or("").trim().to_owned();
    if let Some(rest) = line.strip_prefix("returned ")
        && let Some((returned, region, bytes)) = parse_answer(rest)
    {
        return ChildOutcome::Returned {
            returned,
            region,
            bytes,
        };
    }
    if let Some(rest) = line.strip_prefix("faulted ") {
        return ChildOutcome::Faulted(rest.to_owned());
    }
    if let Some(rest) = line.strip_prefix("refused ") {
        return ChildOutcome::Faulted(format!("refused {rest}"));
    }
    let signal = match output.status.code() {
        Some(code) => format!("exit status {code}"),
        None => "a signal with no exit status".to_owned(),
    };
    ChildOutcome::Crashed(signal)
}

/// Where the qemu leg places the code, which the script fixes. A return value
/// inside the image is compared as an offset from the image base, because the
/// two sides do not place the image at the same address.
const ORACLE_SEGMENT_BASE: u64 = 0x4000_0000;
/// The lowest address the qemu leg's segment covers.
const ORACLE_SEGMENT_LOW: u64 = 0x1000;

/// Is the engine's answer the same as the reference's?
///
/// The region must be byte-identical. The return value must be equal, or - when
/// both sides return an address inside the image they loaded, which is what a
/// function returning a string constant does - the same offset into that image.
/// Comparing raw addresses would call every such function a mismatch for a
/// reason that is not a wrong answer.
fn same_answer(
    returned: u64,
    region: u64,
    reference_x0: u64,
    reference_region: u64,
    image_length: u64,
) -> bool {
    if region != reference_region {
        return false;
    }
    if returned == reference_x0 {
        return true;
    }
    let engine_inside = returned >= ORACLE_SEGMENT_LOW && returned < image_length;
    let reference_inside = reference_x0 >= ORACLE_SEGMENT_BASE;
    if engine_inside && reference_inside {
        return returned == reference_x0 - ORACLE_SEGMENT_BASE + ORACLE_SEGMENT_LOW;
    }
    false
}

/// Parse `x0=0x.. region=0x.. bytes=<hex>` into the answer.
fn parse_answer(text: &str) -> Option<(u64, u64, Vec<u8>)> {
    let mut returned = None;
    let mut region = None;
    let mut bytes = Vec::new();
    for field in text.split_whitespace() {
        let (name, value) = field.split_once('=')?;
        match name {
            "bytes" => {
                bytes = value
                    .as_bytes()
                    .chunks(2)
                    .filter_map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
                    .collect();
            }
            "x0" => returned = Some(u64::from_str_radix(value.trim_start_matches("0x"), 16).ok()?),
            "region" => {
                region = Some(u64::from_str_radix(value.trim_start_matches("0x"), 16).ok()?)
            }
            _ => return None,
        }
    }
    Some((returned?, region?, bytes))
}

/// Where the two regions first differ, with both bytes: a digest is a hash of a
/// difference, and the offset is what localizes it.
fn first_difference(engine: &[u8], reference: &[u8]) -> String {
    if engine.is_empty() || reference.is_empty() {
        return "region bytes not compared".to_owned();
    }
    for (offset, (left, right)) in engine.iter().zip(reference.iter()).enumerate() {
        if left != right {
            return format!(
                "first differing byte at {offset:#x}: engine {left:#04x}, qemu {right:#04x}"
            );
        }
    }
    "regions equal".to_owned()
}

/// Ask the qemu leg what the same function answers, or `None` when it cannot
/// answer at all - which is a bucket of its own, not a mismatch.
/// How the reference engine ended a run, which is the question a fault asks.
/// The oracle already says `no-answer <reason>` when qemu itself faults or exits
/// non-zero, so a fault can be asked whether it is the code's or the harness's
/// without any argument about which region an address falls in.
enum OracleOutcome {
    Returned(u64, u64, Vec<u8>),
    NoAnswer(String),
    Unavailable,
}

/// One in `SAMPLE_MOD` functions, chosen by a hash of the address rather than by
/// position, so the sample can be stated in a sentence and checked by anyone.
const SAMPLE_MOD: u64 = 36;

fn sampled(address: u64) -> bool {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in address.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash.is_multiple_of(SAMPLE_MOD)
}

fn oracle_outcome(script: &str, manifest: &str, address: u64, depth: usize) -> OracleOutcome {
    let Ok(output) = std::process::Command::new("python3")
        .arg(script)
        .arg(manifest)
        .arg(format!("{address:#x}"))
        .arg(depth.to_string())
        .output()
    else {
        return OracleOutcome::Unavailable;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next().unwrap_or("").trim();
    if let Some(reason) = line.strip_prefix("no-answer ") {
        return OracleOutcome::NoAnswer(reason.to_owned());
    }
    match line.strip_prefix("returned ").and_then(parse_answer) {
        Some((x0, region, bytes)) => OracleOutcome::Returned(x0, region, bytes),
        None => OracleOutcome::Unavailable,
    }
}

/// The value-only form, for the comparison the returned path does.
fn oracle_answer(
    script: &str,
    manifest: &str,
    address: u64,
    depth: usize,
) -> Option<(u64, u64, Vec<u8>)> {
    match oracle_outcome(script, manifest, address, depth) {
        OracleOutcome::Returned(x0, region, bytes) => Some((x0, region, bytes)),
        _ => None,
    }
}

/// The cause the translator named, as one line, so the refusal rows stay a
/// table rather than a paragraph.
fn cause_of(error: &translation_core::TranslationError) -> String {
    let text = format!("{error}");
    let text = text.split(':').next().unwrap_or(&text).trim().to_owned();
    // A refusal that names a target address is one cause, not one cause per
    // address: the address is the example, and the table is keyed by the cause.
    match text.split_once(" to 0x") {
        Some((head, _)) => format!("{head} to a target with no body in the unit"),
        None => text,
    }
}

/// Enter `address` with the fixed input set and return a digest of what came
/// back: the return value and the input region's bytes after the call.
fn enter(
    runtime: &mut TranslationRuntime,
    address: u64,
    arguments_for_entry: [u64; 8],
    objects: &[&translation_core::guest::elf::LoadedLibrary],
) -> Result<(u64, u64, Vec<u8>), String> {
    enter_with_watch(runtime, address, arguments_for_entry, objects, true)
}

/// `enter`, with the second pass the producer report needs.
///
/// The register ring watches one register, and only from the point the watch was
/// set: a fault whose base register is some other one has no writer recorded in
/// that run, which says nothing about the producer. `may_retry` is what lets the
/// same call run a second time with the watch moved onto the register that
/// faulted. The guest is deterministic here, so the same access faults again and
/// the ring holds its writer. Two passes at most: the second cannot ask for a
/// third.
fn enter_with_watch(
    runtime: &mut TranslationRuntime,
    address: u64,
    arguments_for_entry: [u64; 8],
    objects: &[&translation_core::guest::elf::LoadedLibrary],
    may_retry: bool,
) -> Result<(u64, u64, Vec<u8>), String> {
    let entry_address = address;
    let mut memory = GuestMemory::new().map_err(|error| format!("guest memory: {error}"))?;
    // A guest that cannot read its own library faults on every global and every
    // constant loaded through the image. Map the objects the caller loaded into
    // the memory the call runs against, which is the same memory the loader
    // chose addresses in.
    for object in objects {
        object
            .map_into(&mut memory)
            .map_err(|error| format!("mapping the library: {error}"))?;
    }
    for index in 0..INPUT_REGIONS as u64 {
        memory
            .map_zeroed(INPUT_BASE + index * INPUT_STRIDE, INPUT_SIZE)
            .map_err(|error| format!("mapping input region {index}: {error}"))?;
    }
    memory
        .map_zeroed(THREAD_POINTER, 4096)
        .map_err(|error| format!("mapping the thread pointer region: {error}"))?;

    let mut registers = [0u64; 31];
    registers[..8].copy_from_slice(&arguments_for_entry);
    let mut context = GuestContext::entered_at(address);
    context.registers = registers;
    context.sp = memory.stack_pointer();
    // A process has a thread pointer and libc reads it constantly: `mrs x0,
    // tpidr_el0` then a load from it. Leaving it zero made every such read a null
    // dereference, which is one environment variable and one experiment away from
    // being told apart from a translation defect.
    context.thread_pointer = THREAD_POINTER;
    let spans: Vec<(u64, u64)> = memory
        .regions()
        .map(|(base, bytes)| (base, base + bytes.len() as u64))
        .collect();
    context.memory = &mut memory;
    context.steps = MAX_EXECUTION_STEPS as u64;

    let returned = match runtime.call(address, &mut context) {
        Ok(value) => value,
        Err(EngineError::GuestMemory { address, pc }) => {
            let class = address.map(|address| where_the_address_falls(address, &spans));
            // The same three facts for every fault, whichever side of a region
            // boundary the address fell on: the difference between the two
            // populations is the question, and a report that only describes one
            // of them cannot answer it.
            let diagnosis = producer_of(runtime, &memory, &context, pc);
            let first = fault_reason(address, pc, class, &diagnosis);
            if may_retry && let Some(register) = diagnosis.unwatched {
                // This run's ring was not watching the register that faulted,
                // so it says nothing about the producer. Move the watch and run
                // the same call again; the second pass reports on its own fault.
                runtime.watch_register(Some(register));
                return match enter_with_watch(
                    runtime,
                    entry_address,
                    arguments_for_entry,
                    objects,
                    false,
                ) {
                    Err(second) => Err(second),
                    Ok(_) => Err(format!(
                        "{first} |producer: the watch was moved to x{register} and the same call did not fault again"
                    )),
                };
            }
            return Err(first);
        }
        Err(error) => return Err(format!("fault: {error}")),
    };
    let region = memory
        .regions()
        .find(|(base, _)| *base == INPUT_BASE)
        .map(|(_, bytes)| bytes.to_vec())
        .unwrap_or_default();
    Ok((returned, digest(&region), region))
}

/// FNV-1a over the return value and the region, so both sides of a comparison
/// can compute it the same way.
fn digest(region: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in region.iter() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
