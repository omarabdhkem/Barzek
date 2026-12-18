fn main() {
    println!("cargo:rerun-if-changed=src/itf/native_bridge_itf.c");
    println!("cargo:rerun-if-changed=src/itf/native_bridge_abi.h");
    println!("cargo:rerun-if-changed=src/itf/exports.map");

    cc::Build::new()
        .file("src/itf/native_bridge_itf.c")
        .include("src/itf")
        .std("c11")
        .warnings(true)
        .extra_warnings(true)
        .pic(true)
        .compile("native_bridge_itf");

    // rustc links cdylibs with `--exclude-libs,ALL`, which hides symbols
    // coming from native static archives. `NativeBridgeItf` is the official
    // dlsym entry point, so an extra version script re-exports it.
    let manifest_dir =
        std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let exports = std::path::Path::new(&manifest_dir).join("src/itf/exports.map");
    println!(
        "cargo:rustc-cdylib-link-arg=-Wl,--version-script={}",
        exports.display()
    );
}
