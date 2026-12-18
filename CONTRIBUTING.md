# Contributing

Thanks for helping improve `android-oem-bridge`. Please keep changes focused
and include the device, Android version, and relevant logs when reporting
compatibility behavior. Do not commit proprietary firmware, personal data, or
credentials.

## Development setup

Use the provided devcontainer or install Rust stable (1.85 or newer).

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench --no-run
```

Android target builds are optional and require the Android NDK; they are not
part of the default validation commands.

## Before submitting

- Format Rust code with `cargo fmt --all -- --check`.
- Run `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`, and `cargo bench --no-run`.
- Describe any platform-specific limitations.
- Keep public interfaces and documentation aligned with the implementation.

## Scope

The workspace is limited to `crates/translation-core` and
`crates/proxy-bridge`. Do not add crates or features for unimplemented
engine or NativeBridge work; those belong to the v0.3.0-beta roadmap.

Upstream projects (Berberis, Digitalis) are external references only; this
workspace does not build or integrate them.
