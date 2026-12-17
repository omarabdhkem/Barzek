# Contributing

Thanks for helping improve `android-oem-bridge`. Please keep changes focused
and include the device, Android version, and relevant logs when reporting
compatibility behavior. Do not commit proprietary firmware, personal data, or
credentials.

## Development setup

Use the provided devcontainer or install Rust stable and the Android targets:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cargo build --workspace
cargo test --workspace
```

## Before submitting

- Format Rust code with `cargo fmt --all`.
- Run `cargo test --workspace` and describe any platform-specific limitations.
- Keep public interfaces and documentation aligned with the implementation.
- Use the relevant issue template for compatibility reports or missing HAL requests.

## Scope

The project provides initial analysis and integration interfaces. Please avoid
including OEM binaries or asserting compatibility without reproducible evidence.
