//! `barzek-run`: load an ARM64 shared object, call one function, print the
//! result.
//!
//! This is the project's progress measure. `barzek-run lib.so add 20 22`
//! printing `42` is the whole engine working on one real object: the loader read
//! the file, the guest memory holds the image, the translator lowered the
//! function, the runtime entered it with a guest stack, and the answer came back
//! out of the calling convention.
//!
//! Usage:
//!
//! ```text
//! barzek-run <library.so> <function> [argument...]
//! barzek-run --emit-fixture <path>
//! barzek-run --emit-pair <directory>
//! barzek-run --pair <library.so> <library.so>
//! barzek-run --same-bytes <library.so> <function>
//! ```
//!
//! Arguments are integers, decimal or `0x`-prefixed, at most six, which is the
//! number of guest argument registers the entry carries. The result is printed
//! as an unsigned decimal on stdout. A load, translation or execution failure
//! goes to stderr and exits non-zero, and nothing is printed on stdout - the tool
//! never prints a number it did not get from the guest.
//!
//! `--emit-fixture` writes the executable fixture object (`guest::images`) to a
//! path and exits, printing nothing. `--emit-pair` writes two objects that each
//! hold a different constant, and `--pair` loads both and prints the constant
//! each one reads out of its own image, with both resident - the step-3 check
//! that two libraries can be at once and neither sees the other's data.
//!
//! `--same-bytes` translates one function at its own address and again with
//! every body shifted by a whole window, and prints `identical` or the first
//! byte that differs with both windows around it. It is the acceptance for the
//! property that a translation reads the address it runs at rather than the one
//! it was compiled for, and it is meant to be pointed at a function with a call
//! in it (`calls_add` in the fixture) so the unit path is the one it exercises.

use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

use translation_core::guest::code_map::code_map_for;
use translation_core::guest::elf::{LibrarySet, LoadedLibrary};
use translation_core::guest::images::{constant_image, image};
use translation_core::{
    EngineError, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, TranslationRuntime,
    TranslationUnit, TranslatorBackend, UnitBody,
};

/// The number of integer argument registers the entry carries.
const MAX_ARGUMENTS: usize = 6;

/// The two constants `--emit-pair` writes and `--pair` reads back.
const PAIR: [(u64, &str); 2] = [
    (0xaaaa_0000_1111_2222, "a.so"),
    (0xbbbb_0000_3333_4444, "b.so"),
];

const USAGE: &str = "usage: barzek-run <library.so> <function> [argument...]\n       \
                     barzek-run --emit-fixture <path>\n       \
                     barzek-run --emit-pair <directory>\n       \
                     barzek-run --pair <library.so> <library.so>\n       \
                     barzek-run --same-bytes <library.so> <function>";

/// The window `--same-bytes` shifts every body by: a whole `adrp` page and a
/// different high byte of every `imm32`, so a site that only half-shifts shows.
const SAME_BYTES_SHIFT: u64 = 0x1000_0000;

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let text = |index: usize| arguments.get(index).map(|value| value.to_string_lossy());
    match text(0).as_deref() {
        Some("--emit-fixture") => match arguments.get(1) {
            Some(path) => write_object(Path::new(path), &image()),
            None => usage(),
        },
        Some("--emit-pair") => match arguments.get(1) {
            Some(directory) => {
                let directory = Path::new(directory);
                for (value, name) in PAIR {
                    let status = write_object(&directory.join(name), &constant_image(value));
                    if status != ExitCode::SUCCESS {
                        return status;
                    }
                }
                ExitCode::SUCCESS
            }
            None => usage(),
        },
        Some("--pair") => match (arguments.get(1), arguments.get(2)) {
            (Some(a), Some(b)) => pair(Path::new(a), Path::new(b)),
            _ => usage(),
        },
        Some("--same-bytes") => match (arguments.get(1), arguments.get(2)) {
            (Some(library), Some(function)) => {
                same_bytes(Path::new(library), &function.to_string_lossy())
            }
            _ => usage(),
        },
        _ => {
            let (Some(library), Some(function)) = (text(0), text(1)) else {
                return usage();
            };
            let values = match parse_arguments(arguments[2..].to_vec()) {
                Ok(values) => values,
                Err(message) => {
                    eprintln!("barzek-run: {message}");
                    return usage();
                }
            };
            match run(Path::new(library.as_ref()), &function, values) {
                Ok(result) => {
                    println!("{result}");
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("barzek-run: {message}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn write_object(path: &Path, bytes: &[u8]) -> ExitCode {
    match std::fs::write(path, bytes) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("barzek-run: writing {}: {error}", path.display());
            ExitCode::FAILURE
        }
    }
}

fn parse_arguments(raw: Vec<OsString>) -> Result<[u64; MAX_ARGUMENTS], String> {
    if raw.len() > MAX_ARGUMENTS {
        return Err(format!(
            "{} arguments given, and the entry carries {MAX_ARGUMENTS}",
            raw.len()
        ));
    }
    let mut values = [0u64; MAX_ARGUMENTS];
    for (slot, argument) in raw.iter().enumerate() {
        let text = argument
            .to_str()
            .ok_or_else(|| format!("argument {slot} is not valid UTF-8"))?;
        values[slot] = match text.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16),
            None => text.parse(),
        }
        .map_err(|_| format!("argument {slot} is not an integer: {text}"))?;
    }
    Ok(values)
}

/// The guest's memory with every given object resident at its reserved address.
fn memory_with(libraries: &[&LoadedLibrary]) -> Result<GuestMemory, String> {
    let mut memory = GuestMemory::new().map_err(|error| format!("guest memory: {error}"))?;
    for library in libraries {
        library
            .map_into(&mut memory)
            .map_err(|error| format!("mapping the image into guest memory: {error}"))?;
    }
    Ok(memory)
}

/// Enter `function` in `library` on `memory` and return what the guest answered.
fn call(
    library: &LoadedLibrary,
    function: &str,
    arguments: [u64; MAX_ARGUMENTS],
    mut memory: GuestMemory,
) -> Result<u64, String> {
    let symbol = library.symbol(function).map_err(|error| {
        let available: Vec<String> = library
            .symbols()
            .map(|symbols| symbols.into_iter().map(|symbol| symbol.name).collect())
            .unwrap_or_default();
        format!(
            "{function}: {error} (defined here: {})",
            available.join(", ")
        )
    })?;
    let map = code_map_for(library).map_err(|error| format!("{function}: {error}"))?;
    let runtime = TranslationRuntime::new(map);

    // The guest's argument registers, in the order the caller gave them: X0 is
    // the first argument, which is what AAPCS64 says and what the entry stub of
    // a translated block reads.
    let mut registers = [0u64; 31];
    registers[..MAX_ARGUMENTS].copy_from_slice(&arguments);

    let mut context = GuestContext::entered_at(symbol.address);
    context.registers = registers;
    // The guest's stack is the one the memory region created, and its
    // pointer is where that region ends. Zero is not a stack pointer: a
    // function that saves anything would fault on its first frame access.
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.fault = 0;
    context.memory = &mut memory;
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    // The fault is the `Err` now, so it is matched rather than read out of the
    // context afterwards. An `.expect` here would abort on exactly the case the
    // sentences below exist for, and the sentence is what a person reads when a
    // run stops.
    match runtime.call(symbol.address, &mut context) {
        Ok(result) => Ok(result),
        Err(EngineError::GuestMemory {
            address: Some(address),
            pc: Some(pc),
        }) => Err(format!(
            "{function} faulted on a guest memory access at {address:#x}, in the instruction at {pc:#x}"
        )),
        Err(EngineError::GuestMemory {
            address: Some(address),
            pc: None,
        }) => Err(format!(
            "{function} faulted on a guest memory access at {address:#x}"
        )),
        Err(error) => Err(format!("{function} faulted: {error}")),
    }
}

/// Load `library`, call `function` with `arguments` and return its result.
///
/// One path: the same loader, the same code map, the same runtime and the same
/// guest memory the bridge uses, with the guest's own stack pointer at entry.
fn run(
    library_path: &Path,
    function: &str,
    arguments: [u64; MAX_ARGUMENTS],
) -> Result<u64, String> {
    // A library is loaded with its dependencies, not alone: libc imports 25
    // symbols from `ld-linux-aarch64.so.1`, and one of them is the
    // `_rtld_global_ro` its ifunc resolvers read the capability word from. The
    // set is built from the object's own directory, which is the only place a
    // dependency is looked for. An object with no `DT_NEEDED` entries loads as a
    // set of one, so this is the same path for every library and the command
    // line does not change.
    let directory = library_path.parent().unwrap_or(Path::new("."));
    let mut set = LibrarySet::load(library_path, directory)
        .map_err(|error| format!("{}: {error}", library_path.display()))?;
    // Eagerly: a slot still pending when something calls through it is a state
    // the engine should not have.
    set.resolve_ifuncs()
        .map_err(|error| format!("{}: resolving ifunc slots: {error}", library_path.display()))?;
    let objects: Vec<&LoadedLibrary> = set.objects().iter().collect();
    let memory = memory_with(&objects)?;
    call(set.root(), function, arguments, memory)
}

/// Load both objects and print the constant each reads, with both resident.
fn pair(first: &Path, second: &Path) -> ExitCode {
    let loaded: Result<Vec<LoadedLibrary>, String> = [first, second]
        .iter()
        .map(|path| {
            LoadedLibrary::load(path).map_err(|error| format!("{}: {error}", path.display()))
        })
        .collect();
    let loaded = match loaded {
        Ok(loaded) => loaded,
        Err(message) => {
            eprintln!("barzek-run: {message}");
            return ExitCode::FAILURE;
        }
    };
    for library in &loaded {
        println!("library {:#x}", library.base());
    }
    let borrowed: Vec<&LoadedLibrary> = loaded.iter().collect();
    for library in &loaded {
        let memory = match memory_with(&borrowed) {
            Ok(memory) => memory,
            Err(message) => {
                eprintln!("barzek-run: {message}");
                return ExitCode::FAILURE;
            }
        };
        match call(library, "load_const", [0; MAX_ARGUMENTS], memory) {
            Ok(value) => println!("{value:#018x}"),
            Err(message) => {
                eprintln!("barzek-run: {message}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}

/// Translate `function` at its own address and again shifted, and say whether
/// the two translations are the same bytes.
///
/// Every body the library defines goes into both units, so a call to a sibling
/// resolves inside the unit exactly as it does at run time, and the comparison
/// covers the call lowering, the return-address dispatch and the fault site a
/// body falls into - the sites a leaf function never reaches.
fn same_bytes(library_path: &Path, function: &str) -> ExitCode {
    let library = match LoadedLibrary::load(library_path) {
        Ok(library) => library,
        Err(error) => {
            eprintln!("barzek-run: {}: {error}", library_path.display());
            return ExitCode::FAILURE;
        }
    };
    let entry = match library.symbol(function) {
        Ok(symbol) => symbol.address,
        Err(error) => {
            eprintln!("barzek-run: {function}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let symbols = match library.symbols() {
        Ok(symbols) => symbols,
        Err(error) => {
            eprintln!("barzek-run: {}: {error}", library_path.display());
            return ExitCode::FAILURE;
        }
    };
    let bodies: Vec<(u64, Vec<u8>)> = symbols
        .iter()
        .filter(|symbol| symbol.size > 0)
        .filter_map(|symbol| {
            library
                .code_for(symbol)
                .ok()
                .map(|code| (symbol.address, code.to_vec()))
        })
        .collect();
    let shifted: Vec<(u64, Vec<u8>)> = bodies
        .iter()
        .map(|(address, code)| (address + SAME_BYTES_SHIFT, code.clone()))
        .collect();
    let at_entry = match translated(&bodies, entry) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("barzek-run: {function} at {entry:#x}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let at_shifted = match translated(&shifted, entry + SAME_BYTES_SHIFT) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!(
                "barzek-run: {function} at {:#x}: {error}",
                entry + SAME_BYTES_SHIFT
            );
            return ExitCode::FAILURE;
        }
    };
    if at_entry == at_shifted {
        println!(
            "identical: {function} emits {} bytes at {entry:#x} and at {:#x}",
            at_entry.len(),
            entry + SAME_BYTES_SHIFT
        );
        return ExitCode::SUCCESS;
    }
    let at = at_entry
        .iter()
        .zip(at_shifted.iter())
        .position(|(left, right)| left != right);
    match at {
        Some(at) => {
            let from = at.saturating_sub(4);
            let to = (at + 8).min(at_entry.len().min(at_shifted.len()));
            println!(
                "differs: byte {at} of {} and {}",
                at_entry.len(),
                at_shifted.len()
            );
            println!("at {entry:#x}: {:#04x?}", &at_entry[from..to]);
            println!(
                "at {:#x}: {:#04x?}",
                entry + SAME_BYTES_SHIFT,
                &at_shifted[from..to]
            );
        }
        None => println!(
            "differs: lengths {} and {}",
            at_entry.len(),
            at_shifted.len()
        ),
    }
    ExitCode::FAILURE
}

/// Translate one unit: these bodies, entered at `entry`.
fn translated(bodies: &[(u64, Vec<u8>)], entry: u64) -> Result<Vec<u8>, String> {
    let unit_bodies: Vec<UnitBody<'_>> = bodies
        .iter()
        .map(|(address, code)| UnitBody {
            address: *address,
            code,
        })
        .collect();
    let unit = TranslationUnit::new(&unit_bodies, entry);
    let block = TranslatorBackend::new()
        .translate_unit(&unit)
        .map_err(|error| error.to_string())?;
    block
        .into_code()
        .map(|code| code.to_vec())
        .ok_or_else(|| "the translator emitted no code for this unit".to_owned())
}
