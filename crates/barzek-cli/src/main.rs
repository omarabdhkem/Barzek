//! `barzek-run`: load an ARM64 shared object, call one function, print the
//! result.
//!
//! This is the project's progress measure. `barzek-run lib.so add 20 22`
//! printing `42` is the whole engine working on one real object: the loader read
//! the file, the guest memory holds the image, the translator lowered the
//! function, the runtime entered it with a guest stack, and the answer came back
//! out of the calling convention.
//!
//! Usage: `barzek-run <library.so> <function> [argument...]`
//!
//! `barzek-run --emit-fixture <path>` writes the executable fixture object
//! (`guest::images`) to `<path>` and exits, so the tool can be tried without a
//! shared object to hand. It prints nothing on success: the only thing this
//! program ever prints on stdout is a result.
//!
//! Arguments are integers, decimal or `0x`-prefixed, at most six of them, which
//! is the number of guest argument registers the entry carries. The result is
//! printed as an unsigned decimal on stdout. A load, translation or execution
//! failure goes to stderr and exits non-zero, and nothing is printed on stdout -
//! the tool never prints a number it did not get from the guest.

use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

use translation_core::TranslationRuntime;
use translation_core::guest::code_map::code_map_for;
use translation_core::guest::elf::LoadedLibrary;
use translation_core::{GUEST_MEMORY_FAULT, GuestContext, GuestMemory, MAX_EXECUTION_STEPS};

/// The number of integer argument registers the entry carries.
const MAX_ARGUMENTS: usize = 6;

fn main() -> ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    let usage = "usage: barzek-run <library.so> <function> [argument...]";
    let (Some(first), Some(second)) = (arguments.next(), arguments.next()) else {
        eprintln!("{usage}");
        return ExitCode::from(2);
    };
    if first == "--emit-fixture" {
        let path = Path::new(&second);
        return match std::fs::write(path, translation_core::guest::images::image()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("barzek-run: writing {}: {error}", path.display());
                ExitCode::FAILURE
            }
        };
    }
    let (library_path, function) = (first, second);
    let values = match parse_arguments(arguments.collect()) {
        Ok(values) => values,
        Err(message) => {
            eprintln!("barzek-run: {message}");
            eprintln!("{usage}");
            return ExitCode::from(2);
        }
    };
    match run(
        Path::new(&library_path),
        &function.to_string_lossy(),
        values,
    ) {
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

/// Load `library`, call `function` with `arguments` and return its result.
///
/// One path: the same loader, the same code map, the same runtime and the same
/// guest memory the bridge uses, with the guest's own stack pointer at entry.
fn run(
    library_path: &Path,
    function: &str,
    arguments: [u64; MAX_ARGUMENTS],
) -> Result<u64, String> {
    let library = LoadedLibrary::load(library_path)
        .map_err(|error| format!("{}: {error}", library_path.display()))?;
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
    let map = code_map_for(&library).map_err(|error| format!("{function}: {error}"))?;
    let runtime = TranslationRuntime::new(map);

    let mut memory = GuestMemory::new().map_err(|error| format!("guest memory: {error}"))?;
    memory
        .map_region(library.base(), library.image().to_vec())
        .map_err(|error| format!("mapping the image into guest memory: {error}"))?;

    // The guest's argument registers, in the order the caller gave them: X0 is
    // the first argument, which is what AAPCS64 says and what the entry stub of
    // a translated block reads.
    let mut registers = [0u64; 31];
    registers[..MAX_ARGUMENTS].copy_from_slice(&arguments);

    let mut context = GuestContext {
        registers,
        // The guest's stack is the one the memory region created, and its
        // pointer is where that region ends. Zero is not a stack pointer: a
        // function that saves anything would fault on its first frame access.
        sp: memory.stack_pointer(),
        flags: 0,
        fault: 0,
        memory: &mut memory,
        steps: MAX_EXECUTION_STEPS as u64,
        thread_pointer: 0,
        exception: 0,
        exception_pc: 0,
        fault_address: 0,
        fault_address_valid: 0,
    };
    let result = runtime.call(symbol.address, &mut context);
    match context.fault {
        0 => Ok(result),
        GUEST_MEMORY_FAULT => Err(format!(
            "{function} faulted on a guest memory access at {:#x}",
            context.fault_address
        )),
        fault => Err(format!("{function} faulted with code {fault}")),
    }
}
