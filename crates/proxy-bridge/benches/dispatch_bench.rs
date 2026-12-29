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
                ..Options::default()
            },
        ),
    ] {
        let runtime = TranslationRuntime::with_options(map.clone(), options);
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = GuestContext::entered_at(caller);
        context.registers = [0; 31];
        context.sp = memory.stack_pointer();
        context.flags = 0;
        context.thread_pointer = 0;
        context.exception = 0;
        context.exception_pc = 0;
        context.fault_address = 0;
        context.fault_address_valid = 0;
        context.fault = 0;
        context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
        context.memory = &mut memory;
        // One run outside the measurement: the loop has to have dispatched, or
        // the number below is the cost of something else.
        let result = runtime
            .call(caller, &mut context)
            .expect("the chain returns a result");
        assert_eq!(result, 123, "{label}: the callee's value comes back");
        assert_eq!(
            context.fault, 0,
            "{label}: the chain finished without a fault"
        );

        group.bench_function(label, |bencher| {
            bencher.iter(|| {
                context.fault = 0;
                context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
                let result = runtime
                    .call(std::hint::black_box(caller), &mut context)
                    .expect("the chain returns a result");
                std::hint::black_box(result)
            });
        });
    }
    // The probe: where the remaining nanoseconds go. One entry of the caller's
    // block, called directly with the arguments the dispatcher passes, so the
    // difference between this and `dispatch/returning-call` is the boundary, the
    // lock, the lookup and the outcome handling rather than the block.
    let runtime = TranslationRuntime::with_options(map.clone(), Options::default());
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext::entered_at(caller);
    context.registers = [0; 31];
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let entry = runtime.entry(caller).expect("the caller resolves");
    // One run outside the measurement, so the entry is warm and the chain is
    // known to dispatch: the block hands the callee's address back.
    let first = entry(0, 0, 0, 0, 0, 0, &mut context);
    assert_eq!(
        first.result, 123,
        "one entry runs the whole chain: since #202 the call and the return are jumps inside the unit"
    );
    assert_eq!(first.next, 0, "and the chain ends inside that entry");
    let chain_sp = context.sp;
    group.bench_function("direct-entry", |bencher| {
        bencher.iter(|| {
            context.fault = 0;
            context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
            context.sp = chain_sp;
            let outcome = entry(0, 0, 0, 0, 0, 0, std::hint::black_box(&mut context));
            std::hint::black_box(outcome)
        });
    });

    // The fixed per-entry overhead with no call and no return in it: a leaf body
    // that neither calls nor returns, through the whole `call` path.
    let mut leaf = translation_core::CodeMap::new();
    leaf.insert(0x1000, vec![0x60, 0x0f, 0x80, 0xd2, 0xc0, 0x03, 0x5f, 0xd6])
        .expect("the leaf body");
    let leaf_runtime = TranslationRuntime::new(leaf);
    let mut leaf_memory = GuestMemory::new().expect("guest memory");
    let mut leaf_context = GuestContext::entered_at(0x1000);
    leaf_context.registers = [0; 31];
    leaf_context.sp = leaf_memory.stack_pointer();
    leaf_context.flags = 0;
    leaf_context.thread_pointer = 0;
    leaf_context.exception = 0;
    leaf_context.exception_pc = 0;
    leaf_context.fault_address = 0;
    leaf_context.fault_address_valid = 0;
    leaf_context.fault = 0;
    leaf_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    leaf_context.memory = &mut leaf_memory;
    assert_eq!(
        leaf_runtime
            .call(0x1000, &mut leaf_context)
            .expect("the chain returns a result"),
        123,
        "the leaf body returns its value"
    );
    group.bench_function("leaf-through-runtime", |bencher| {
        bencher.iter(|| {
            leaf_context.fault = 0;
            leaf_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
            let result = leaf_runtime
                .call(std::hint::black_box(0x1000), &mut leaf_context)
                .expect("the chain returns a result");
            std::hint::black_box(result)
        });
    });

    // One shape, built one way. Each row is a body in a map of one region, entered
    // through the same resolved entry, with the same reset before every iteration,
    // so each increment is a subtraction inside one shape rather than a difference
    // between two code shapes.
    //
    // `ret`, then `stp; ret`, then `stp; ldp; ret`: the memory term is the third
    // minus the second, and the first is the floor for entering a translated body
    // at all.
    let bodies: [(&str, Vec<u32>); 3] = [
        ("direct-entry-ret", vec![0xd65f_03c0]),
        ("direct-entry-stp-ret", vec![0xa9bf_7bfd, 0xd65f_03c0]),
        (
            "direct-entry-stp-ldp-ret",
            vec![0xa9bf_7bfd, 0xa8c1_7bfd, 0xd65f_03c0],
        ),
    ];
    for (label, words) in bodies {
        let mut body_map = translation_core::CodeMap::new();
        body_map
            .insert(
                0x1000,
                words.iter().flat_map(|word| word.to_le_bytes()).collect(),
            )
            .expect("one body");
        let body_runtime = TranslationRuntime::new(body_map);
        let mut body_memory = GuestMemory::new().expect("guest memory");
        let sp = body_memory.stack_pointer();
        let mut body_context = GuestContext::entered_at(0x1000);
        body_context.registers = [0; 31];
        body_context.sp = sp;
        body_context.flags = 0;
        body_context.thread_pointer = 0;
        body_context.exception = 0;
        body_context.exception_pc = 0;
        body_context.fault_address = 0;
        body_context.fault_address_valid = 0;
        body_context.fault = 0;
        body_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
        body_context.memory = &mut body_memory;
        let body_entry = body_runtime.entry(0x1000).expect("the body resolves");
        let warm = body_entry(0, 0, 0, 0, 0, 0, &mut body_context);
        assert_eq!(warm.next, 0, "{label}: the body ends the chain");
        group.bench_function(label, |bencher| {
            bencher.iter(|| {
                body_context.fault = 0;
                body_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
                body_context.sp = sp;
                let outcome = body_entry(0, 0, 0, 0, 0, 0, std::hint::black_box(&mut body_context));
                std::hint::black_box(outcome)
            });
        });
    }

    // The same body with the stack at the far end of the scan. `resolve` walks
    // `regions` in base order and the stack sits at the top of the address space, so
    // filling the low addresses pushes it to the sixty-fourth entry: this row is the
    // scan the emitted path pays for the two accesses in `stp; ldp; ret`, and the
    // difference from the row above is what the scan costs in situ.
    let mut full_map = translation_core::CodeMap::new();
    full_map
        .insert(
            0x1000,
            [0xa9bf_7bfdu32, 0xa8c1_7bfd, 0xd65f_03c0]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect(),
        )
        .expect("one body");
    let full_runtime = TranslationRuntime::new(full_map);
    let mut full_memory = GuestMemory::new().expect("guest memory");
    for index in 0..63u64 {
        full_memory
            .map_region(0x1000_0000 + index * 0x1000, vec![0u8; 0x1000])
            .expect("one of sixty-three extra regions");
    }
    let full_sp = full_memory.stack_pointer();
    let mut full_context = GuestContext::entered_at(0x1000);
    full_context.registers = [0; 31];
    full_context.sp = full_sp;
    full_context.flags = 0;
    full_context.thread_pointer = 0;
    full_context.exception = 0;
    full_context.exception_pc = 0;
    full_context.fault_address = 0;
    full_context.fault_address_valid = 0;
    full_context.fault = 0;
    full_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    full_context.memory = &mut full_memory;
    let full_entry = full_runtime.entry(0x1000).expect("the body resolves");
    let full_warm = full_entry(0, 0, 0, 0, 0, 0, &mut full_context);
    assert_eq!(
        full_warm.next, 0,
        "the sixty-four-region body ends the chain"
    );
    assert_eq!(
        full_context.fault, 0,
        "and it did not fault on the stack store"
    );
    group.bench_function("direct-entry-stp-ldp-ret-64-regions", |bencher| {
        bencher.iter(|| {
            full_context.fault = 0;
            full_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
            full_context.sp = full_sp;
            let outcome = full_entry(0, 0, 0, 0, 0, 0, std::hint::black_box(&mut full_context));
            std::hint::black_box(outcome)
        });
    });

    // The same sixty-four regions with the accessed address in the first one: `sp`
    // points into the lowest region, so `resolve` stops at its first entry. Same
    // memory, same body, same region count as the row above; the difference between
    // the two is the scan and nothing else.
    // A second sandbox with the same sixty-three extra regions, so the row below
    // does not alias the one above; the two are laid out identically.
    let mut low_memory = GuestMemory::new().expect("guest memory");
    for index in 0..63u64 {
        low_memory
            .map_region(0x1000_0000 + index * 0x1000, vec![0u8; 0x1000])
            .expect("one of sixty-three extra regions");
    }
    let mut low_context = GuestContext::entered_at(0x1000);
    low_context.registers = [0; 31];
    low_context.sp = 0x1000_0800;
    low_context.flags = 0;
    low_context.thread_pointer = 0;
    low_context.exception = 0;
    low_context.exception_pc = 0;
    low_context.fault_address = 0;
    low_context.fault_address_valid = 0;
    low_context.fault = 0;
    low_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    low_context.memory = &mut low_memory;
    let low_warm = full_entry(0, 0, 0, 0, 0, 0, &mut low_context);
    assert_eq!(low_warm.next, 0, "the low-stack body ends the chain");
    assert_eq!(
        low_context.fault, 0,
        "and it did not fault on the low stack store"
    );
    group.bench_function("direct-entry-stp-ldp-ret-64-regions-low-sp", |bencher| {
        bencher.iter(|| {
            low_context.fault = 0;
            low_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
            low_context.sp = 0x1000_0800;
            let outcome = full_entry(0, 0, 0, 0, 0, 0, std::hint::black_box(&mut low_context));
            std::hint::black_box(outcome)
        });
    });

    // The floor with sixty-four regions: a body that touches nothing must not care
    // how many regions the sandbox holds, or the scan is reaching a body with no
    // access in it and the subtraction above is not the scan.
    let mut ret_map = translation_core::CodeMap::new();
    ret_map
        .insert(0x1000, 0xd65f_03c0u32.to_le_bytes().to_vec())
        .expect("one body");
    let ret_runtime = TranslationRuntime::new(ret_map);
    let ret_entry = ret_runtime.entry(0x1000).expect("the body resolves");
    let ret64_warm = ret_entry(0, 0, 0, 0, 0, 0, &mut low_context);
    assert_eq!(
        ret64_warm.next, 0,
        "the sixty-four-region ret body ends the chain"
    );
    group.bench_function("direct-entry-ret-64-regions", |bencher| {
        bencher.iter(|| {
            low_context.fault = 0;
            low_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
            low_context.sp = 0x1000_0800;
            let outcome = ret_entry(0, 0, 0, 0, 0, 0, std::hint::black_box(&mut low_context));
            std::hint::black_box(outcome)
        });
    });

    // The reviewer's row: the same two memory instructions in a three-body unit.
    // The chain's block carries three bodies and the `stp; ldp; ret` block carries
    // one, so if the memory helper reaches a different path in a three-body unit
    // this row is where that shows: the guest work here is `stp; bl; ldp; ret` plus
    // a `ret` callee and a `ret` continuation, and the callee does nothing.
    let mut three = translation_core::CodeMap::new();
    three
        .insert(0x1000, vec![0xfd, 0x7b, 0xbf, 0xa9, 0x3f, 0x00, 0x00, 0x94])
        .expect("the caller's entry");
    three
        .insert(0x1008, vec![0xfd, 0x7b, 0xc1, 0xa8, 0xc0, 0x03, 0x5f, 0xd6])
        .expect("the caller's continuation");
    three
        .insert(0x1100, 0xd65f_03c0u32.to_le_bytes().to_vec())
        .expect("the callee");
    let three_runtime = TranslationRuntime::new(three);
    let mut three_memory = GuestMemory::new().expect("guest memory");
    let three_sp = three_memory.stack_pointer();
    let mut three_context = GuestContext::entered_at(0x1000);
    three_context.registers = [0; 31];
    three_context.sp = three_sp;
    three_context.flags = 0;
    three_context.thread_pointer = 0;
    three_context.exception = 0;
    three_context.exception_pc = 0;
    three_context.fault_address = 0;
    three_context.fault_address_valid = 0;
    three_context.fault = 0;
    three_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    three_context.memory = &mut three_memory;
    let three_entry = three_runtime.entry(0x1000).expect("the unit resolves");
    let three_warm = three_entry(0, 0, 0, 0, 0, 0, &mut three_context);
    assert_eq!(three_warm.next, 0, "the three-body unit ends the chain");
    group.bench_function("direct-entry-three-body-memory", |bencher| {
        bencher.iter(|| {
            three_context.fault = 0;
            three_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
            three_context.sp = three_sp;
            let outcome = three_entry(0, 0, 0, 0, 0, 0, std::hint::black_box(&mut three_context));
            std::hint::black_box(outcome)
        });
    });

    // The call itself, with no block behind it: the same signature, called through
    // a stable pointer, returning without touching anything. The difference from
    // `direct-entry-ret` is the block's own code - the frame setup and the epilogue
    // a body pays whether or not it uses them. A stable pointer bounds the indirect
    // call from below; it says nothing about a real call site whose target changes.
    extern "C" fn nothing(
        _: u64,
        _: u64,
        _: u64,
        _: u64,
        _: u64,
        _: u64,
        _: *mut GuestContext,
    ) -> translation_core::runtime::Outcome {
        translation_core::runtime::Outcome::default()
    }
    let nothing_entry: translation_core::runtime::BlockEntry = nothing;
    let mut nothing_memory = GuestMemory::new().expect("guest memory");
    let nothing_sp = nothing_memory.stack_pointer();
    let mut nothing_context = GuestContext::entered_at(0x1000);
    nothing_context.registers = [0; 31];
    nothing_context.sp = nothing_sp;
    nothing_context.flags = 0;
    nothing_context.thread_pointer = 0;
    nothing_context.exception = 0;
    nothing_context.exception_pc = 0;
    nothing_context.fault_address = 0;
    nothing_context.fault_address_valid = 0;
    nothing_context.fault = 0;
    nothing_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    nothing_context.memory = &mut nothing_memory;
    group.bench_function("direct-entry-nothing", |bencher| {
        bencher.iter(|| {
            nothing_context.fault = 0;
            nothing_context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
            nothing_context.sp = nothing_sp;
            let outcome =
                nothing_entry(0, 0, 0, 0, 0, 0, std::hint::black_box(&mut nothing_context));
            std::hint::black_box(outcome)
        });
    });

    // The scan, from the public API. The same address read against a memory where
    // its region is the first one and against a memory where it is the
    // sixty-fourth, which is the linear scan `resolve` does with a bounds check per
    // access. The difference is what the scan costs per region; what is left is the
    // load and the call.
    let base = 0x1000_0000u64;
    // `GuestMemory::new` already holds the stack region, so sixty-three more fill
    // the sixty-four a sandbox can have.
    let address = base + 62 * 0x1000 + 0x10;
    let mut first = GuestMemory::new().expect("guest memory");
    first
        .map_region(address & !0xfff, vec![0u8; 0x1000])
        .expect("one region");
    let mut last = GuestMemory::new().expect("guest memory");
    for index in 0..63u64 {
        last.map_region(base + index * 0x1000, vec![0u8; 0x1000])
            .expect("one of sixty-three extra regions");
    }
    group.bench_function("memory/read-u64-first-region", |bencher| {
        bencher.iter(|| {
            let value = first.read_u64(std::hint::black_box(address));
            std::hint::black_box(value)
        });
    });
    group.bench_function("memory/read-u64-sixty-fourth-region", |bencher| {
        bencher.iter(|| {
            let value = last.read_u64(std::hint::black_box(address));
            std::hint::black_box(value)
        });
    });
    group.bench_function("memory/write-u64-first-region", |bencher| {
        bencher.iter(|| {
            first
                .write_u64(std::hint::black_box(address), std::hint::black_box(7))
                .expect("the address is mapped")
        });
    });

    group.finish();
    criterion.final_summary();
}
