# Security policy

## Scope

`android-oem-bridge` is an alpha proof of concept. **It is not a security
boundary.** The bridge deliberately does not sandbox guest code from the host,
does not validate memory ordering, and does not support the isolation features
(relocations, TLS, namespaces, signal handling) that a production
`NativeBridge` needs. Running untrusted ARM64 binaries through it is not
supported.

What is worth reporting:

- Memory-safety bugs in the ELF loader, the decoder, the code emitter, or the
  W^X transition (`crates/proxy-bridge/src/elf.rs`,
  `crates/translation-core/src/exec_mem.rs`).
- Cases where a malformed ELF or instruction stream causes a panic, an
  out-of-bounds access, or executable memory that is also writable.
- Supply-chain issues in the build (a dependency or workflow that could
  execute unreviewed code in CI).

Design limits that are already documented in
[`docs/NATIVE_BRIDGE_CONTRACT.md`](docs/NATIVE_BRIDGE_CONTRACT.md) and
[`README.md`](README.md#what-is-not-implemented) are not vulnerabilities.

## Reporting

Do not open a public issue for a security report. Use GitHub's private
vulnerability reporting from the repository's **Security** tab (Security
advisories → Report a vulnerability). If that is unavailable, contact the
maintainer, [@omarabdhkem](https://github.com/omarabdhkem), by direct message
on GitHub and ask for a private channel.

Please include: the commit you tested, the host OS and architecture, the Rust
version, a minimal reproducer if you have one, and the impact you believe it
has.

## What to expect

- Acknowledgement within 7 days.
- An assessment and a fix plan, or a clear explanation of why the report is a
  documented limitation, within 30 days.
- Credit in the advisory and release notes if you want it.

## Supported versions

Only the tip of `main` is supported. Pre-1.0 releases are not patched.
