//! Classify what one guest object imports, and where each import resolves.
//!
//! ```text
//! cargo run -p proxy-bridge --example symbol_binding -- \
//!     /tmp/libc6/usr/lib/aarch64-linux-gnu/libc.so.6 \
//!     /tmp/libc6/usr/lib/aarch64-linux-gnu
//! ```
//!
//! The object and every soname its `DT_NEEDED` names are read from the second
//! argument and from nowhere else. The listing does not stop at the first
//! import that cannot be bound, because an object that cannot bind all of them
//! is exactly the case that needs the complete list: the milestone's honest
//! result for `libc.so.6` is a count of imports, a count of the ones that
//! resolve, and the soname each unresolved one names.
//!
//! Nothing here changes the engine; it asks the loader a question.

use std::path::PathBuf;

use proxy_bridge::elf::LibrarySet;

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (Some(library), Some(directory)) = (arguments.next(), arguments.next()) else {
        eprintln!("usage: symbol_binding <library> <dependency directory>");
        std::process::exit(2);
    };
    let library = PathBuf::from(library);
    let directory = PathBuf::from(directory);

    let set = match LibrarySet::inspect(&library, &directory) {
        Ok(set) => set,
        Err(error) => {
            eprintln!("{}: {error}", library.display());
            std::process::exit(1);
        }
    };

    println!("object: {}", library.display());
    println!("soname: {:?}", set.root().soname());
    println!("needed: {:?}", set.root().needed());
    println!("loaded objects:");
    for object in set.objects() {
        println!(
            "  {:?} base=0x{:x} needed={:?}",
            object.soname(),
            object.base(),
            object.needed()
        );
    }

    let imports = set.imports();
    println!("\n{} imports:", imports.len());
    let mut resolved = 0usize;
    for import in &imports {
        match (&import.resolved_in, import.address) {
            (Some(soname), Some(address)) => {
                resolved += 1;
                println!("  {:30} -> {soname} + 0x{:x}", import.name, address);
            }
            _ => println!(
                "  {:30} unresolved, needed from {}",
                import.name,
                import
                    .wanted_from
                    .as_deref()
                    .unwrap_or("<no version-need entry>")
            ),
        }
    }
    println!(
        "\n{resolved} of {} imports resolve against the objects available; {} do not",
        imports.len(),
        imports.len() - resolved
    );
}
