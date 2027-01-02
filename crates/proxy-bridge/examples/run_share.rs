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
        let runtime = TranslationRuntime::new(map);
        if let Some(error) = runtime.translates(address).err() {
            let alone = code_map_from_bodies(&[(address, code.to_vec())], &library.slots);
            let alone_ok =
                alone.is_ok_and(|alone| TranslationRuntime::new(alone).translates(address).is_ok());
            if !alone_ok {
                println!("refused {}", cause_of(&error));
                return;
            }
        }
        // The guest has to be able to read its own library. The manifest's
        // addresses are the object's own vaddrs, and nothing was mapped there:
        // the child entered with no objects, so its memory held the input
        // regions, the thread-pointer page and the stack and nothing else. A
        // function that read a global, a constant or its own rodata faulted
        // against an address that is inside the image in a real process, and the
        // report called that band "a virtual address used without the image
        // base" - the same gap `loaded_map_counts` names one function away, in
        // the same words: "Leaving this out made every such read a fault against
        // an address that is inside the image in a real process."
        //
        // So the child loads the object the way that path does, runs the loaded
        // address against the mapped image, and reports the base it ran at, so
        // the comparison against qemu can hold both sides to offsets.
        // Where DT_NEEDED sonames are looked for. The corpus extracts each
        // package into its own root, so the object's own directory holds the
        // object and nothing it imports, and the whole set is refused before a
        // single function runs. `--library-dir` names a directory that holds
        // every object in the run, linked by the soname its importers ask for.
        let directory = match flag_value(&arguments, "--library-dir") {
            Some(path) => PathBuf::from(path),
            None => library
                .image_path
                .parent()
                .unwrap_or(Path::new("."))
                .to_path_buf(),
        };
        let mut set =
            match translation_core::guest::elf::LibrarySet::load(&library.image_path, &directory) {
                Ok(set) => set,
                Err(error) => {
                    println!("faulted the library could not be loaded: {error}");
                    println!("needed {}", needed_report(&library, &directory, None));
                    return;
                }
            };
        if let Err(error) = set.resolve_ifuncs() {
            println!("faulted the library's ifuncs could not be resolved: {error}");
            return;
        }
        let loaded = set.root();
        let Ok(symbol) = loaded.symbol(&function.name) else {
            println!("no-body");
            return;
        };
        // Every object in the set, not just the root: a library runs with its
        // imports bound, and a map holding only the root refuses every call into
        // a dependency with "no region of the code map covers".
        let Ok(loaded_map) = translation_core::guest::code_map::code_map_for_set(&set) else {
            println!("refused code map");
            return;
        };
        let objects: Vec<&translation_core::guest::elf::LoadedLibrary> =
            set.objects().iter().collect();
        let mut runtime = TranslationRuntime::new(loaded_map);
        // The thread-local descriptor resolver is the one body this map holds that no
        // library contains: the loader writes its address into every descriptor it
        // applies, so the guest will call it. It goes in by the same route every other
        // body takes - the map is what tells the translator where a body starts - and
        // it is not counted as a body a library offers, because the share is counted
        // from the manifests and this body is in none of them.
        if let Err(error) = runtime.insert_body(
            translation_core::guest::elf::TLSDESC_RESOLVER,
            translation_core::guest::elf::tlsdesc_resolver_body(),
        ) {
            println!("faulted the thread-local resolver could not be added: {error}");
            return;
        }
        let base = loaded.base();
        // A branch into a mapped region that no body covers is a body the map has
        // not been told about: a PLT stub, a veneer, a thunk. Walking from the
        // target is what discovers it, and the walk runs to a fixed point because
        // a new body can name new targets. It is bounded, and what the bound did
        // is printed rather than left in the code: a discovery that stopped at
        // the fixed point and one that stopped at the limit are different facts,
        // and a silent walk is how a hang looks from outside.
        let walked = walk(
            &mut runtime,
            symbol.address,
            arguments_for_entry,
            &objects,
            enter,
            |target| discover_body(&set, target),
        );
        let WalkOutcome {
            outcome,
            passes,
            added,
            stopped,
            records: pass_records,
            targets: targets_seen,
        } = walked;
        match outcome {
            Ok((returned, digest, region)) => println!(
                "returned x0={returned:#x} region={digest:#x} base={base:#x} bytes={}",
                region
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            ),
            Err(reason) => println!("faulted {reason}"),
        }
        // The parent reads the first line as the answer, so these follow it. The
        // needed report is a diagnostic: printed first, it was read as the answer,
        // and every control export came back as "needed control.so" instead of
        // "returned ..." - which is a failure that looks like a result.
        println!("discovery {stopped}: {passes} passes, {added} bodies added");
        // The record above goes to stderr and, on this harness, does not reach the
        // summary: the walk runs in a child whose stderr the parent captures and does
        // not read. This line is the one that does reach the summary - the same
        // printer as the "at the pass limit" line beside it - so the one fact that
        // decides the fix travels with it: what the map holds at the target the walk
        // kept coming back to. "inside a body" means the walk is chasing something it
        // has; "the next region starts N bytes on" means the trim destroyed a real
        // body; "nothing" means discovery and the map disagree about the address.
        if stopped != "at the fixed point"
            && let Some((target, count)) = targets_seen.iter().max_by_key(|(_, count)| **count)
        {
            println!(
                "discovery target: {target:#x} seen {count}x, map at the target: {}",
                runtime.describe_address(*target)
            );
        }
        // Only when the walk did not converge: on the fixed point these lines would be
        // noise for nine thousand functions, and the record exists to answer a
        // question that only the limit raises. stderr, because the parent reads
        // stdout as the answer and a diagnostic printed there is read as one.
        if stopped != "at the fixed point" {
            for record in &pass_records {
                eprintln!("{record}");
            }
            let repeated = targets_seen.values().filter(|count| **count > 1).count();
            eprintln!(
                "discovery-pass summary: {} distinct targets over {passes} passes, {repeated} of them repeated, {added} bodies inserted",
                targets_seen.len()
            );
        }
        println!("needed {}", needed_report(&library, &directory, Some(&set)));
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

    // Read once: the child has to be told the same directory the parent was, or the
    // two halves of one run load the library differently.
    let library_dir = flag_value(&arguments, "--library-dir");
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
            match run_in_a_child(&manifest, function.address, depth, library_dir.as_deref()) {
                ChildOutcome::Returned {
                    returned,
                    region,
                    bytes,
                    base,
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
                                    base,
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
    /// The object file the manifest's addresses belong to. The child loads it
    /// rather than running the addresses bare.
    image_path: PathBuf,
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
        image_path,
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
                                loaded.base(),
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

/// What this library's DT_NEEDED entries were, and which of them the loader
/// found.
///
/// The child is the only thing that knows what was resolved: a table built from
/// the manifests would be a second copy of the fact, computed by different code,
/// and the two would disagree silently the day the loader changed. `set` is
/// `None` when the set could not be loaded at all, which is itself the finding -
/// a library that failed to load and one that loaded with nothing to report must
/// not read the same.
fn needed_report(
    library: &LibraryImage,
    directory: &Path,
    set: Option<&translation_core::guest::elf::LibrarySet>,
) -> String {
    let root = match set {
        Some(set) => set.root(),
        None => {
            // Without a set there is nothing parsed to ask, so the sonames come
            // from the file itself. An object that cannot be read reports that.
            let needed: Vec<String> = std::process::Command::new("readelf")
                .arg("-dW")
                .arg(&library.image_path)
                .output()
                .ok()
                .map(|done| String::from_utf8_lossy(&done.stdout).into_owned())
                .map(|text| {
                    text.lines()
                        .filter_map(|line| line.split("Shared library: [").nth(1))
                        .map(|tail| tail.split(']').next().unwrap_or("").to_owned())
                        .collect()
                })
                .unwrap_or_default();
            let entries: Vec<String> = needed
                .into_iter()
                .map(|soname| {
                    let found = directory.join(&soname).is_file();
                    format!("{soname}={}", if found { "present" } else { "absent" })
                })
                .collect();
            return format!("{} {}", library.name, entries.join(","));
        }
    };
    let entries: Vec<String> = root
        .needed()
        .iter()
        .map(|soname| {
            let resolved = set.is_some_and(|set| {
                set.objects()
                    .iter()
                    .any(|object| object.soname() == Some(soname.as_str()))
            });
            format!(
                "{soname}={}",
                if resolved { "resolved" } else { "unresolved" }
            )
        })
        .collect();
    format!("{} {}", library.name, entries.join(","))
}

/// How many discovery passes a child may run before it stops and says so.
///
/// A walk that keeps adding bodies while the guest does nothing is a hang from
/// outside, and the bound is what makes it a number instead of a silence.
const DISCOVERY_PASS_LIMIT: usize = 32;

/// What a walk did on the way to its answer.
struct WalkOutcome {
    /// The guest's answer, or the reason it stopped.
    outcome: Result<(u64, u64, Vec<u8>), String>,
    passes: usize,
    added: usize,
    /// "at the fixed point" or "at the pass limit" - two different facts.
    stopped: &'static str,
    /// One line per pass, kept for the limit case only.
    records: Vec<String>,
    /// Every target the walk tried, and how many times.
    targets: std::collections::HashMap<u64, usize>,
}

/// Run the guest, and when it faults on a target no body covers, discover that body
/// and run again - to a fixed point, or to a bound.
///
/// This is a function rather than a loop inside `run` because it is the part that has
/// been wrong: a walk that stops at its bound, or that keeps finding the same target,
/// can only be exercised through a ten-minute corpus run while it lives inline. Here
/// the two things it does - run the guest, discover a body - are closures, so a test
/// can drive it with a map it builds and a discovery it writes, and assert what the
/// walk does instead of inferring it from a corpus.
fn walk<E, D>(
    runtime: &mut TranslationRuntime,
    address: u64,
    arguments: [u64; 8],
    objects: &[&translation_core::guest::elf::LoadedLibrary],
    mut run_guest: E,
    mut discover: D,
) -> WalkOutcome
where
    E: FnMut(
        &mut TranslationRuntime,
        u64,
        [u64; 8],
        &[&translation_core::guest::elf::LoadedLibrary],
    ) -> Result<(u64, u64, Vec<u8>), String>,
    D: FnMut(u64) -> Option<Vec<(u64, Vec<u8>)>>,
{
    let mut passes = 0usize;
    let mut added = 0usize;
    let mut stopped = "at the fixed point";
    let mut records: Vec<String> = Vec::new();
    let mut targets: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    let outcome = loop {
        match run_guest(runtime, address, arguments, objects) {
            Ok(answer) => break Ok(answer),
            Err(reason) => {
                let Some(target) = uncovered_call_target(&reason) else {
                    break Err(reason);
                };
                // The bound is checked before the discovery, not after it: a pass
                // that will not be inserted is work the walk should not do, and the
                // fixture caught exactly one wasted discovery per walk when the
                // check sat below this call.
                if passes >= DISCOVERY_PASS_LIMIT {
                    stopped = "at the pass limit";
                    break Err(reason);
                }
                // A target the map already covers is not a hole in the map. Discovery
                // would hand back bytes the map holds, the insert would be trimmed or
                // refused, and the walk would spend its whole bound asking the same
                // question - which is the corpus: 32 passes, one target, no progress.
                // The two things it can mean are a coverage test that disagrees with
                // the map, and a body the trim cut shorter than the call site. Both are
                // facts to report, not a walk to finish.
                let described = runtime.describe_address(target);
                if described.starts_with("inside a body") {
                    let count = {
                        let occurrences = targets.entry(target).or_insert(0);
                        *occurrences += 1;
                        *occurrences
                    };
                    if count > 1 {
                        stopped = "covered but still uncovered";
                        break Err(format!(
                            "{reason}; the map says `{described}` at {target:#x}, and the runtime still reports it uncovered"
                        ));
                    }
                    records.push(format!(
                        "discovery-pass {}: target {target:#x} seen {count}x, covered already: {described}",
                        passes + 1
                    ));
                    passes += 1;
                    continue;
                }
                let Some(bodies) = discover(target) else {
                    break Err(reason);
                };
                let occurrences = targets.entry(target).or_insert(0);
                *occurrences += 1;
                let addresses: Vec<u64> = bodies.iter().map(|(address, _)| *address).collect();
                let mut inserted = 0usize;
                let mut first_error = String::new();
                for (at, code) in bodies {
                    match runtime.insert_body(at, code) {
                        Ok(()) => {
                            inserted += 1;
                            added += 1;
                        }
                        Err(error) => {
                            if first_error.is_empty() {
                                first_error = format!("{error}");
                            }
                        }
                    }
                }
                records.push(format!(
                    "discovery-pass {}: target {target:#x} seen {}x, discovered [{}], inserted {inserted}/{}, map at the target: {}, first error {}",
                    passes + 1,
                    occurrences,
                    addresses
                        .iter()
                        .map(|address| format!("{address:#x}"))
                        .collect::<Vec<_>>()
                        .join(" "),
                    addresses.len(),
                    runtime.describe_address(target),
                    if first_error.is_empty() { "none".to_string() } else { first_error },
                ));
                passes += 1;
            }
        }
    };
    WalkOutcome {
        outcome,
        passes,
        added,
        stopped,
        records,
        targets,
    }
}

#[cfg(test)]
mod walk_tests {
    use super::*;
    use translation_core::CodeMap;

    fn runtime() -> TranslationRuntime {
        TranslationRuntime::new(CodeMap::new())
    }

    fn objects() -> Vec<&'static translation_core::guest::elf::LoadedLibrary> {
        Vec::new()
    }

    #[test]
    fn a_walk_that_answers_first_time_does_no_passes() {
        let mut runtime = runtime();
        let walked = walk(
            &mut runtime,
            0x1000,
            [0; 8],
            &objects(),
            |_, _, _, _| Ok((7, 0xaa, vec![1, 2, 3])),
            |_| None,
        );
        assert_eq!(walked.outcome, Ok((7, 0xaa, vec![1, 2, 3])));
        assert_eq!(walked.passes, 0);
        assert_eq!(walked.added, 0);
        assert_eq!(walked.stopped, "at the fixed point");
        assert!(walked.records.is_empty(), "no pass, no record");
    }

    #[test]
    fn a_fault_that_names_no_target_stops_where_it_is() {
        // Nothing to discover: the fault is the answer, and the walk must not invent
        // a pass for it. This is the case that a bound can hide - a walk that counted
        // a pass per attempt would report the limit on a fault that never asked for a
        // body.
        let mut runtime = runtime();
        let walked = walk(
            &mut runtime,
            0x1000,
            [0; 8],
            &objects(),
            |_, _, _, _| Err("faulted guest raised Exception #0".to_owned()),
            |_| None,
        );
        assert!(walked.outcome.is_err());
        assert_eq!(walked.passes, 0);
        assert_eq!(walked.stopped, "at the fixed point");
    }

    #[test]
    fn a_walk_that_keeps_faulting_on_one_target_reports_the_bound_with_its_count() {
        // The corpus case, in a fixture: every pass discovers the same target, the
        // insert is refused because the address is already there, and nothing changes.
        // The walk must reach the bound, say so, and carry the target and its count -
        // the two facts the record exists to print.
        let mut runtime = runtime();
        let target = 0x4000u64;
        let mut discovered = 0usize;
        let walked = walk(
            &mut runtime,
            0x1000,
            [0; 8],
            &objects(),
            |_, _, _, _| {
                Err(format!(
                    "faulted no region of the code map covers call target {target:#x}"
                ))
            },
            |asked| {
                discovered += 1;
                assert_eq!(asked, target, "the walk asks for the target it was given");
                // Nothing to add: the map never comes to cover the target, so this is
                // the one shape that still reaches the bound. A discovery that inserts
                // anything covers the target, and the walk then reports the
                // contradiction after one pass instead - which is the case below.
                Some(Vec::new())
            },
        );
        assert!(walked.outcome.is_err());
        assert_eq!(walked.stopped, "at the pass limit");
        assert_eq!(walked.passes, DISCOVERY_PASS_LIMIT);
        assert_eq!(walked.records.len(), DISCOVERY_PASS_LIMIT);
        assert_eq!(walked.targets.get(&target), Some(&DISCOVERY_PASS_LIMIT));
        assert_eq!(
            discovered, DISCOVERY_PASS_LIMIT,
            "one discovery per pass, no more"
        );
        assert!(
            walked.records[0].contains("seen 1x")
                && walked.records[0].contains("map at the target:"),
            "the record names the count and what the map holds, got `{}`",
            walked.records[0]
        );
    }

    #[test]
    fn a_target_the_trim_cuts_short_is_reported_instead_of_walking_the_bound() {
        // The corpus, without the corpus. The map holds a body whose start is two bytes
        // after the target, so the body discovery hands up is trimmed to two bytes and
        // the guest faults on the same target again. That is the shape of the run that
        // printed 32 passes: one target, no progress. The assertion is that the walk
        // terminates and says what the map holds rather than spending its bound.
        let mut runtime = runtime();
        let target = 0x5000u64;
        runtime
            .insert_body(target + 2, vec![0x1f, 0x20, 0x03, 0xd5])
            .expect("a body after the target, so the trim has an end to bite");
        let mut discovered = 0usize;
        let walked = walk(
            &mut runtime,
            0x1000,
            [0; 8],
            &objects(),
            |_, _, _, _| {
                Err(format!(
                    "faulted no region of the code map covers call target {target:#x}"
                ))
            },
            |asked| {
                discovered += 1;
                assert_eq!(asked, target, "the walk asks for the target it was given");
                Some(vec![(target, vec![0xd5, 0x03, 0x20, 0x1f])])
            },
        );
        assert!(walked.outcome.is_err());
        assert_eq!(
            walked.stopped, "covered but still uncovered",
            "the walk must report the contradiction, not the bound"
        );
        assert!(
            walked.passes < DISCOVERY_PASS_LIMIT,
            "passes {} is the bound, not a report",
            walked.passes
        );
        assert_eq!(walked.added, 1, "the trimmed piece went in once");
        assert_eq!(discovered, 1, "and it was discovered once");
        let reason = walked.outcome.unwrap_err();
        assert!(
            reason.contains(&format!("{target:#x}")) && reason.contains("inside a body"),
            "the report names the target and what the map holds, got `{reason}`"
        );
        assert_eq!(
            walked.records.len(),
            1,
            "one record: the pass that inserted the trimmed piece, then the stop"
        );
        assert!(
            walked.records[0].contains("inserted 1/1")
                && walked.records[0].contains("inside a body at 0x5000 of 2 bytes"),
            "the record says the trim cut the piece to two bytes, got `{}`",
            walked.records[0]
        );
    }

    #[test]
    fn a_target_the_map_already_covers_is_a_contradiction_not_a_discovery() {
        // Fix A's own case: the map covers the target from the first byte, so discovery
        // has nothing to add and must not be called at all. One pass, no insert, and a
        // stop that says which address contradicts which.
        let mut runtime = runtime();
        let target = 0x6000u64;
        runtime
            .insert_body(target, vec![0xd5, 0x03, 0x20, 0x1f])
            .expect("a body over the target");
        let walked = walk(
            &mut runtime,
            0x1000,
            [0; 8],
            &objects(),
            |_, _, _, _| {
                Err(format!(
                    "faulted no region of the code map covers call target {target:#x}"
                ))
            },
            |_| panic!("a target the map covers has nothing to discover"),
        );
        assert!(walked.outcome.is_err());
        assert_eq!(walked.stopped, "covered but still uncovered");
        assert_eq!(walked.passes, 1, "one pass, then the contradiction");
        assert_eq!(walked.added, 0);
        assert_eq!(walked.targets.get(&target), Some(&2));
    }

    #[test]
    fn a_branch_inside_a_covered_body_discovers_the_address_the_refusal_names() {
        // The corpus, read properly. The runtime is entering a body the map holds,
        // and the translator refuses a branch inside it to an address the map has no
        // body for. The address to discover is the branch's, not the body's: reading
        // the outer one sends discovery to a target the map already covers, which is
        // refused as an overlap and walked thirty-two times.
        let mut runtime = runtime();
        let entered = 0x6000u64;
        let uncovered = 0x9000u64;
        runtime
            .insert_body(entered, vec![0xd5, 0x03, 0x20, 0x1f])
            .expect("the body the runtime is entering");
        let mut asked: Vec<u64> = Vec::new();
        let mut answers = 0usize;
        let walked = walk(
            &mut runtime,
            0x1000,
            [0; 8],
            &objects(),
            |_, _, _, _| {
                answers += 1;
                if answers == 1 {
                    Err(format!(
                        "faulted call target {entered:#x} was refused: call or branch to {uncovered:#x}, which no region of the code map covers"
                    ))
                } else {
                    Ok((3, 0xbb, Vec::new()))
                }
            },
            |target| {
                asked.push(target);
                Some(vec![(target, vec![0xd5, 0x03, 0x20, 0x1f])])
            },
        );
        assert_eq!(
            asked,
            vec![uncovered],
            "discovery goes to the address the refusal names, not the body it was entering"
        );
        assert_eq!(walked.outcome, Ok((3, 0xbb, Vec::new())));
        assert_eq!(walked.passes, 1);
        assert_eq!(walked.added, 1);
        assert_eq!(walked.stopped, "at the fixed point");
    }

    #[test]
    fn a_refusal_about_a_bodys_contents_is_the_answer_not_a_discovery() {
        // The other half of the same mistake: a call-target fault whose refusal is
        // about the code inside a body the map holds is the translator's answer, and
        // discovering a body for it is asking a question that was already answered.
        let mut runtime = runtime();
        let target = 0x7000u64;
        runtime
            .insert_body(target, vec![0xd5, 0x03, 0x20, 0x1f])
            .expect("a body over the target");
        let walked = walk(
            &mut runtime,
            0x1000,
            [0; 8],
            &objects(),
            |_, _, _, _| {
                Err(format!(
                    "faulted call target {target:#x} was refused: unsupported instruction 0x7e61dbff"
                ))
            },
            |_| panic!("a refusal about a body's contents is not a hole in the map"),
        );
        assert_eq!(walked.passes, 0, "no discovery, no pass");
        assert_eq!(walked.added, 0);
        assert_eq!(walked.stopped, "at the fixed point");
        let reason = walked.outcome.unwrap_err();
        assert!(
            reason.contains("unsupported instruction 0x7e61dbff"),
            "the translator's own refusal is the answer, got `{reason}`"
        );
    }
}

/// The address a refusal says is uncovered, when the refusal is about coverage.
///
/// Only that refusal is a discovery: a wild branch, a refusal the translator
/// made, and a guest fault are answers rather than holes in the map.
///
/// Two things a call-target refusal can mean, and the wording has to be read
/// rather than pattern-matched on "call target". The runtime reports the target it
/// was entering, and when the refusal is the translator's own, the address that is
/// actually uncovered follows it:
///
///     call target 0x6000 was refused: call or branch to 0x9000, which no region
///     of the code map covers
///
/// The address to discover there is 0x9000. Reading the outer address instead sends
/// discovery to a body the map already holds - refused as an overlap, then walked
/// again, which is the run that printed "32 passes, 0/1 bodies added" against a
/// target sitting at the first byte of a known 108-byte body. And a call-target
/// refusal that is not about coverage at all - an instruction the engine cannot
/// lower, a slot it cannot resolve - is the translator's answer about the contents
/// of a body, not a hole in the map, so it must not be parsed as one.
///
/// Debt, written down rather than fixed here: this reads a machine fact out of an
/// English sentence. The uncovered address exists as a field on the runtime's fault
/// and the only place it becomes text is `EngineError`'s `Display`, so a change of
/// wording there silently changes what this discovers - and the walk would then stop
/// on a contradiction that looks like a map bug when the cause is a reworded
/// refusal. The durable fix is for the fault to carry the uncovered address as its
/// own field so the harness reads a value; until then, this comment and that
/// `Display` move together, and a refusal that gains or loses a clause is a change
/// to the corpus's behaviour.
fn uncovered_call_target(reason: &str) -> Option<u64> {
    if !reason.contains("no region of the code map covers") {
        return None;
    }
    // The inner address when the refusal names one, because that is the one the
    // map has no body for; the outer call target only when it does not.
    let named = reason
        .split("call or branch to 0x")
        .nth(1)
        .or_else(|| reason.split("call target 0x").nth(1))?;
    let digits: String = named
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    u64::from_str_radix(&digits, 16).ok()
}

/// The bodies to add for a target inside a mapped region, or `None` when no
/// object's image covers it.
///
/// The bytes run from the target to the end of the object's image, capped, and
/// are split at call sites the way the loader's own map is: the translator stops
/// at a terminator, so the cap bounds the work rather than the body.
fn discover_body(
    set: &translation_core::guest::elf::LibrarySet,
    target: u64,
) -> Option<Vec<(u64, Vec<u8>)>> {
    const CAP: u64 = 64;
    for object in set.objects() {
        let base = object.base();
        let image = object.image();
        let Ok(offset) = usize::try_from(target.checked_sub(base)?) else {
            continue;
        };
        if offset >= image.len() {
            continue;
        }
        let end = (offset + CAP as usize).min(image.len());
        let code = &image[offset..end];
        if code.len() < 4 {
            continue;
        }
        return Some(
            translation_core::guest::code_map::split_at_call_sites(target, code)
                .into_iter()
                .map(|(address, piece)| (address, piece.to_vec()))
                .collect(),
        );
    }
    None
}

/// What one child process reported.
enum ChildOutcome {
    Returned {
        returned: u64,
        region: u64,
        bytes: Vec<u8>,
        /// The base the child loaded the image at, so an answer that points into
        /// the image can be compared as an offset.
        base: u64,
    },
    Faulted(String),
    Crashed(String),
}

/// Run one function in a child of this process and read its one-line answer.
fn run_in_a_child(
    manifest: &str,
    address: u64,
    depth: usize,
    library_dir: Option<&str>,
) -> ChildOutcome {
    let Ok(executable) = std::env::current_exe() else {
        return ChildOutcome::Faulted("the harness cannot find itself".to_owned());
    };
    let mut command = std::process::Command::new(executable);
    command
        .arg("--manifest")
        .arg(manifest)
        .arg("--one")
        .arg(format!("{address:#x}"))
        .arg("--depth")
        .arg(depth.to_string());
    // The child loads the library itself, so a directory the parent was given has
    // to be given to it as well: without this the parent's `--library-dir` reached
    // only the parent, every child resolved DT_NEEDED against the object's own
    // directory, and a corpus package whose siblings live in another package's root
    // failed to load in all eighty-eight children while the flag looked present.
    if let Some(directory) = library_dir {
        command.arg("--library-dir").arg(directory);
    }
    let output = command.output();
    let output = match output {
        Ok(output) => output,
        Err(error) => return ChildOutcome::Faulted(format!("child did not start: {error}")),
    };
    let text = String::from_utf8_lossy(&output.stdout);
    // The first line says which outcome this is; the rest of the paragraph is the
    // answer whenever the outcome is a fault. `returned` and `refused` are one
    // line by construction; a fault is not - a refused fixup set prints a header
    // and then one line per fixup, and a reader that keeps one line keeps the
    // header and loses every name in it. That is what happened on 2 January: the
    // run printed "the loader refuses 142 fixups in this set:" and no names, and
    // the list was already gone here, upstream of the report that was blamed for
    // it.
    let line = text.lines().next().unwrap_or("").trim().to_owned();
    if let Some(rest) = line.strip_prefix("returned ")
        && let Some((returned, region, bytes, base)) = parse_answer(rest)
    {
        return ChildOutcome::Returned {
            returned,
            region,
            bytes,
            base,
        };
    }
    // A child that stopped at the discovery pass limit breaks out of its walk with
    // the reason it could not enter, so its first line is "faulted ..." and it lands
    // here - not in the crash branch below, whose comment used to say otherwise.
    // That is why the record stayed invisible: this branch carried stderr only for
    // the first fault, and a refusal earlier in the run had already taken that flag.
    let discovery_limited = text
        .lines()
        .any(|line| line.starts_with("discovery at the pass limit"));
    let record_available = FIRST_DISCOVERY_RECORD.load(std::sync::atomic::Ordering::Relaxed);
    if let Some(reason) = faulted_reason(&text) {
        let first = FIRST_FAULT_DIAGNOSTICS.swap(false, std::sync::atomic::Ordering::Relaxed);
        let carry = carries_stderr(first, discovery_limited, record_available);
        if discovery_limited && record_available {
            FIRST_DISCOVERY_RECORD.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        return ChildOutcome::Faulted(with_child_stderr(reason, &output.stderr, carry));
    }
    if let Some(rest) = line.strip_prefix("refused ") {
        return ChildOutcome::Faulted(format!("refused {rest}"));
    }
    let signal = match output.status.code() {
        Some(code) => format!("exit status {code}"),
        None => "a signal with no exit status".to_owned(),
    };
    // A child reaches this branch when its first line is neither an answer nor a
    // fault. That is not how a walk that stopped at the pass limit arrives: it
    // breaks out with the reason it could not enter, so its first line is
    // "faulted ..." and it is classified in the fault branch above. The record flag
    // is read there for that reason, and this branch keeps the same rule for a
    // child that really does print "discovery ..." first.
    //
    // Getting this backwards is what kept the record invisible for four runs: the
    // flag was consulted here, where the limited child never arrives, and the fault
    // branch carried stderr only for the first fault - a flag a refusal had already
    // spent. Six discovery lines, 2126 stdout lines, 0 bytes of stderr, four times.
    let first_fault = FIRST_FAULT_DIAGNOSTICS.swap(false, std::sync::atomic::Ordering::Relaxed);
    let carry = carries_stderr(first_fault, discovery_limited, record_available);
    if discovery_limited && record_available {
        FIRST_DISCOVERY_RECORD.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    ChildOutcome::Crashed(with_child_stderr(signal, &output.stderr, carry))
}

/// Whether this child's stderr belongs under its reason.
///
/// Two ways in, and they used to share one flag. A faulting child carries its
/// stderr because it is the first fault. A child that stopped at the discovery
/// pass limit carries it because it is the one child holding the per-pass record.
/// A refusal is neither: it leaves through the same branch, spent the shared flag,
/// and every later child with a record found the flag gone.
fn carries_stderr(first_fault: bool, discovery_limited: bool, record_available: bool) -> bool {
    first_fault || (discovery_limited && record_available)
}

/// Whether the first faulting child has already contributed its stderr.
///
/// One child's diagnostics, not every child's: a run where all 4,542 units fault
/// would otherwise print four thousand copies of the same record, and the corpus
/// report groups fault reasons - a per-child record folded into the reason would
/// turn one class of 4,536 into 4,536 classes of one. The first fault is the one
/// that carries the record; the rest keep the paragraph they had.
static FIRST_FAULT_DIAGNOSTICS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);

/// Whether the first child that stopped at the discovery pass limit has already
/// contributed its stderr.
///
/// Its own flag rather than the fault one: a refusal is not a fault, and a run
/// where any child is refused before the walk reaches its bound spent the fault
/// flag on that refusal and then carried no record for the child that had one.
static FIRST_DISCOVERY_RECORD: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);

/// The fault reason with the faulting child's stderr under it, bounded.
///
/// The child writes its per-pass discovery record to stderr on purpose: the parent
/// reads stdout as the answer, and a diagnostic printed there is read as one. But
/// `Command::output()` captures stderr into a buffer, and nothing read that buffer,
/// so the record was written and dropped - three corpus runs lost it before this,
/// and the failure each time said only "a discovery walk stopped at its bound".
fn with_child_stderr(reason: String, stderr: &[u8], first_fault: bool) -> String {
    if !first_fault {
        return reason;
    }
    let text = String::from_utf8_lossy(stderr);
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if lines.is_empty() {
        return reason;
    }
    let keep = lines.len().saturating_sub(20);
    let mut said = reason;
    said.push_str("\n  the child's stderr, last ");
    said.push_str(&lines[keep..].len().to_string());
    said.push_str(" line(s):");
    for line in &lines[keep..] {
        said.push_str("\n    ");
        said.push_str(line);
    }
    said
}

/// The reason a child faulted, read from its whole stdout.
///
/// The first line says which outcome this is and the rest of the paragraph is the
/// answer whenever the outcome is a fault. `returned` and `refused` are one line
/// by construction; a fault is not - a refused fixup set prints a header and then
/// one line per fixup, and a reader that keeps one line keeps the header and loses
/// every name in it. That is what happened on 2 January: the run printed "the
/// loader refuses 142 fixups in this set:" and no names, and the list was already
/// gone here, upstream of the corpus report that was blamed for it.
fn faulted_reason(stdout: &str) -> Option<String> {
    stdout
        .trim_start()
        .strip_prefix("faulted ")
        .map(|rest| rest.trim().to_owned())
}

/// Where the qemu leg places the code, which the script fixes. A return value
/// inside the image is compared as an offset from the image base, because the
/// two sides do not place the image at the same address.
const ORACLE_SEGMENT_BASE: u64 = 0x4000_0000;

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
    engine_base: u64,
) -> bool {
    if region != reference_region {
        return false;
    }
    if returned == reference_x0 {
        return true;
    }
    // Both sides place the image somewhere of their own choosing, so a returned
    // address inside it is the same answer when the offsets agree. The engine's
    // base is the window its loader handed out and travels with the child's
    // answer; the reference's is the segment its script fixes.
    let Some(reference_offset) = reference_x0.checked_sub(ORACLE_SEGMENT_BASE) else {
        return false;
    };
    if reference_offset >= image_length {
        return false;
    }
    returned.checked_sub(engine_base) == Some(reference_offset)
}

/// Parse `x0=0x.. region=0x.. bytes=<hex>` into the answer.
fn parse_answer(text: &str) -> Option<(u64, u64, Vec<u8>, u64)> {
    let mut returned = None;
    let mut region = None;
    let mut bytes = Vec::new();
    let mut base = 0;
    for field in text.split_whitespace() {
        let (name, value) = field.split_once('=')?;
        match name {
            "base" => base = parse_number(value)?,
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
    Some((returned?, region?, bytes, base))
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
        Some((x0, region, bytes, _base)) => OracleOutcome::Returned(x0, region, bytes),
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
    // The page the descriptor resolver's address points into. A descriptor the loader
    // applied names it, so a guest that reaches its thread-local variable calls it and
    // the bytes have to be where the call lands.
    translation_core::guest::elf::map_tlsdesc_resolver(&mut memory).map_err(|error| {
        // The page is mapped after every object, so an overlap here is an image that
        // covers the resolver's address - not a thread-local fault. Say which, because
        // the two read the same in an error string and want different fixes.
        format!(
            "the thread-local resolver's page at {:#x} could not be mapped, so a library image already covers that address: {error}",
            translation_core::guest::elf::TLSDESC_RESOLVER
        )
    })?;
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
            return Err(match (address, pc, class) {
                (Some(address), Some(pc), Some(class)) => {
                    format!("fault on a guest memory access at {address:#x}, at {pc:#x} [{class}]")
                }
                (Some(address), None, Some(class)) => {
                    format!("fault on a guest memory access at {address:#x} [{class}]")
                }
                _ => "fault on a guest memory access".to_owned(),
            });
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

#[cfg(test)]
mod faulted_reason_tests {
    use super::faulted_reason;

    /// The case that cost run 228: a header that says how many, and every name
    /// on the lines below it. A reader that keeps the first line keeps the count
    /// and loses the names, which is the whole defect.
    #[test]
    fn a_refused_fixup_set_keeps_its_list() {
        let stdout = "faulted the library could not be loaded: unsupported ELF image: \
                      the loader refuses 2 fixups in this set:\n  \
                      unsupported relocation type 4660 for symbol `add` at offset 0x400\n  \
                      unsupported relocation type 22136 for symbol `sub` at offset 0x408\n";
        let reason = faulted_reason(stdout).expect("this stdout is a fault");
        assert!(
            reason.contains("add") && reason.contains("sub"),
            "both refused symbols have to survive, got `{reason}`"
        );
        assert_eq!(
            reason.lines().count(),
            3,
            "one line for the header and one per fixup, got `{reason}`"
        );
        assert!(
            reason.starts_with("the library could not be loaded:"),
            "the paragraph keeps the message it always printed, minus the outcome word, got `{reason}`"
        );
    }

    #[test]
    fn a_one_line_outcome_is_not_a_fault() {
        assert_eq!(
            faulted_reason("returned 0x0 region 1 bytes 0 base 0x0\n"),
            None
        );
        assert_eq!(faulted_reason("no-body\n"), None);
        assert_eq!(
            faulted_reason("faulted no body to offer: 0\n").as_deref(),
            Some("no body to offer: 0")
        );
    }
}

#[cfg(test)]
mod child_stderr_tests {
    use super::{carries_stderr, with_child_stderr};

    /// The bug of runs 253 and 254: the first child through either branch took the
    /// one flag, so a run whose first refusal came before the walk reached its
    /// bound carried no record at all - six discovery lines, no record line.
    ///
    /// Under the old rule (`first` alone) the middle assertion here is false.
    #[test]
    fn a_refusal_does_not_spend_the_discovery_record() {
        assert!(
            carries_stderr(false, true, true),
            "a limited child still owes the record after a refusal spent the fault flag"
        );
        assert!(
            !carries_stderr(false, true, false),
            "once the record is taken, a second limited child must not repeat it"
        );
        assert!(
            carries_stderr(true, false, false),
            "a fault still carries its stderr, as before"
        );
    }

    /// The record that three runs lost: written to stderr by the child, captured
    /// by `Command::output()`, and never read.
    #[test]
    fn the_faulting_childs_stderr_reaches_the_reason() {
        let stderr = b"pass 31: seen 3x target 0x4000, added 1\n\
                       discovery-pass summary: 12 distinct targets over 32 passes, 4 of them repeated, 6 bodies inserted\n";
        let reason = with_child_stderr(
            "a discovery walk stopped at its bound".to_owned(),
            stderr,
            true,
        );
        assert!(
            reason.contains("12 distinct targets over 32 passes"),
            "the summary line has to survive, got `{reason}`"
        );
        assert!(
            reason.contains("seen 3x target 0x4000"),
            "a repeated target is what decides loop against expansion, got `{reason}`"
        );
        assert!(
            reason.starts_with("a discovery walk stopped at its bound"),
            "the reason still leads, got `{reason}`"
        );
    }

    #[test]
    fn a_child_with_no_stderr_keeps_the_reason_it_had() {
        assert_eq!(
            with_child_stderr("no body to offer: 0".to_owned(), b"", true),
            "no body to offer: 0"
        );
    }
}

#[cfg(test)]
mod discovery_record_tests {
    use super::with_child_stderr;

    /// The case run 241 lost: a child that stops at the discovery pass limit prints
    /// "discovery ..." and exits zero, so it is a crash by this harness's reading
    /// and its stderr has to be carried there too - not only for a child that
    /// printed "faulted".
    #[test]
    fn a_stopped_walk_carries_its_record_under_the_signal() {
        let stderr = b"pass 12: seen 4x target 0x55a0, added 0\n\
                       discovery-pass summary: 9 distinct targets over 32 passes, 3 of them repeated, 2 bodies inserted\n";
        let reason = with_child_stderr("exit status 0".to_owned(), stderr, true);
        assert!(
            reason.contains("3 of them repeated"),
            "the repeated count is what decides loop against expansion, got `{reason}`"
        );
        assert!(
            reason.starts_with("exit status 0"),
            "the outcome still leads, got `{reason}`"
        );
    }
}
