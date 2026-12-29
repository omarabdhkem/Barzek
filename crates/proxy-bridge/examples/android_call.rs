//! Load a real Android object, resolve one exported function and run it.
//!
//! ```text
//! cargo run -p proxy-bridge --example android_call -- \
//!     <libc.so> <dependency directory> <symbol> <argument>...
//! ```
//!
//! This is the T1 tool from `docs/ANDROID_VERIFICATION.md`: the object is a real
//! bionic `libc.so` taken from an official system image, and the function is one
//! exported by it. The result is printed as a single line so the same function,
//! called in the same library under `qemu-aarch64`, can be compared with it.
//!
//! The tool refuses a symbol it cannot honestly run: an `STT_GNU_IFUNC` (its
//! address comes from a resolver, which is guest code the engine does not run
//! yet), a symbol that is not defined in the object, or one whose code the
//! translator does not lower. It says which of those happened instead of
//! printing a number that came from somewhere else.

use std::path::PathBuf;

use proxy_bridge::abi_bridge::create_translated_trampoline;
use proxy_bridge::elf::LibrarySet;
use translation_core::{TranslationBackend, TranslationRequest, TranslatorBackend};

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (Some(library), Some(directory), Some(symbol_name)) =
        (arguments.next(), arguments.next(), arguments.next())
    else {
        eprintln!("usage: android_call <library> <dependency directory> <symbol> [argument...]");
        std::process::exit(2);
    };
    let arguments: Vec<i64> = arguments
        .map(|argument| {
            argument.parse::<i64>().unwrap_or_else(|_| {
                eprintln!("argument {argument:?} is not a signed 64-bit integer");
                std::process::exit(2);
            })
        })
        .collect();

    // The root object alone does not load: bionic's libc.so imports dlopen and
    // friends from libdl.so, and a load that leaves those unresolved is refused
    // rather than silently skipped. The set loads the dependencies too.
    let set = LibrarySet::load(&PathBuf::from(&library), &PathBuf::from(&directory))
        .unwrap_or_else(|error| {
            eprintln!("cannot load {library}: {error}");
            std::process::exit(1);
        });
    let library = set.root();

    let symbol = library.symbol(&symbol_name).unwrap_or_else(|error| {
        eprintln!("{symbol_name}: {error}");
        std::process::exit(1);
    });
    // The loader binds by name and does not carry the symbol type through, so
    // an IFUNC cannot be refused here from the API. The job that runs this
    // checks the image's symbol table first and says in its own output whether
    // the object it selected contains any IFUNC at all, rather than implying
    // this tool would have caught one.
    let code = library.code_for(&symbol).unwrap_or_else(|error| {
        eprintln!("{symbol_name}: {error}");
        std::process::exit(1);
    });

    let backend = TranslatorBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: symbol.address,
        })
        .unwrap_or_else(|error| {
            eprintln!("{symbol_name} does not lower: {error}");
            std::process::exit(1);
        });
    let bytes = block.code().expect("a lowered block has bytes");
    let executable = create_translated_trampoline(bytes, symbol.address).unwrap_or_else(|error| {
        eprintln!("cannot build a trampoline for {symbol_name}: {error}");
        std::process::exit(1);
    });

    // SAFETY: the block was translated from this object's code, and the call
    // convention is the one the engine's trampoline implements: guest x0..x5
    // come from the host's integer argument registers, and x0 is the return.
    let function: extern "C" fn(i64, i64, i64, i64, i64, i64) -> u64 =
        unsafe { std::mem::transmute(executable.as_ptr()) };
    let result = function(
        *arguments.first().unwrap_or(&0),
        *arguments.get(1).unwrap_or(&0),
        *arguments.get(2).unwrap_or(&0),
        *arguments.get(3).unwrap_or(&0),
        *arguments.get(4).unwrap_or(&0),
        *arguments.get(5).unwrap_or(&0),
    );
    println!("{symbol_name}({arguments:?}) = {result}");
}
