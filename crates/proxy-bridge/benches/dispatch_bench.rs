//! The dispatcher loop, measured.
//!
//! No other benchmark in the tree enters a chain through `TranslationRuntime`:
//! the array-sum rows translate one leaf body and wrap it in a trampoline, and
//! the four-function chain calls four blocks from a Rust loop in its harness. So
//! a change to the dispatcher has no instrument, which is why #193 could not be
//! written and stopped.
//!
//! This one runs the returning shape from #190 and #192, which the differential
//! suite already asserts agreement on: a caller that calls a callee through a
//! map, and a callee that returns into the caller's continuation. Each iteration
//! crosses the loop twice - once for the call, once for the return - so the loop
//! is on the measured path in both directions.
//!
//! The map comes from `code_map_for`, the same builder the runtime loader uses,
//! and this benchmark asserts the property that map has to have before it
//! measures anything: a body starts at the callee's return address. A map that
//! stops splitting fails here instead of quietly turning this into a leaf
//! measurement.

use std::time::Duration;

use criterion::Criterion;
use proxy_bridge::code_map::code_map_for;
use proxy_bridge::elf::LoadedLibrary;
use translation_core::{GuestContext, GuestMemory, Options, TranslationRuntime};

fn main() {
    // The image is an object with one function that calls another and returns.
    let image = proxy_bridge::fixtures::image_with_a_call();
    let library = LoadedLibrary::from_bytes(&image).expect("the synthetic object loads");
    let map = code_map_for(&library).expect("the object's map builds");
    let caller = library
        .symbols()
        .expect("the object's symbols read")
        .into_iter()
        .find(|symbol| symbol.name == "add")
        .expect("the caller is in the symbol table")
        .address;
    // `stp; bl; ldp; ret`, so the call returns to `caller + 8`.
    let return_address = caller + 8;
    assert!(
        map.body_at(return_address).is_some(),
        "no body starts at the callee's return address {return_address:#x}: the map did not \
         split the caller at its call site, and this benchmark would be measuring a leaf body"
    );

    let mut criterion = Criterion::default().configure_from_args();
    let mut group = criterion.benchmark_group("dispatch");
    group.measurement_time(Duration::from_secs(5));
    for (label, options) in [
        ("returning-call", Options::default()),
        (
            "returning-call-shared-epilogue",
            Options {
                shared_epilogue: true,
            },
        ),
    ] {
        let runtime = TranslationRuntime::with_options(map.clone(), options);
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = GuestContext {
            registers: [0; 31],
            sp: memory.stack_pointer(),
            flags: 0,
            fault: 0,
            steps: translation_core::MAX_EXECUTION_STEPS as u64,
            memory: &mut memory,
        };
        // One run outside the measurement: the loop has to have dispatched, or
        // the number below is the cost of something else.
        let result = runtime.call(caller, &mut context);
        assert_eq!(result, 123, "{label}: the callee's value comes back");
        assert_eq!(
            context.fault, 0,
            "{label}: the chain finished without a fault"
        );

        group.bench_function(label, |bencher| {
            bencher.iter(|| {
                context.fault = 0;
                context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
                let result = runtime.call(std::hint::black_box(caller), &mut context);
                std::hint::black_box(result)
            });
        });
    }
    group.finish();
    criterion.final_summary();
}
