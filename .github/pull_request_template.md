## Summary

<!-- What changes, and why. One or two sentences. -->

## Related issue

<!-- e.g. Closes #18 (M2), or "no issue - small docs fix". -->

## Type of change

- [ ] Bug fix
- [ ] New capability (translation, loader, ABI)
- [ ] Refactor with no behaviour change
- [ ] Tests only
- [ ] Documentation or repository tooling
- [ ] CI or release packaging

## Validation

Paste the result of each command, or say which one you could not run and why.
An unticked box means it did not run.

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `cargo bench --no-run`

## Engine rules

Only for changes that touch translation, decoding, or execution:

- [ ] Every new instruction has a differential test against the interpreter (M2 rule).
- [ ] Unsupported input still returns an explicit `TranslationError`; no silent fallback or partial translation.
- [ ] W^X, bounded execution steps, and "guest memory is virtual, never a host pointer" still hold.
- [ ] `docs/NATIVE_BRIDGE_CONTRACT.md` is updated if the contract or its limits changed.

## Documentation

- [ ] Public items have Rustdoc.
- [ ] README or `docs/` updated if behaviour visible to users changed.
- [ ] No new capability, speed, or compatibility claim without a test or a measurement behind it.

## AI assistance

<!-- Say which agent and model wrote the change, and what it ran. Write "none" if a human wrote all of it. -->

- Tool and model used, if any:
- Commands actually run by the agent:
- What a reviewer should check by hand:

## Notes for the reviewer

<!-- Tradeoffs, follow-ups, or anything you are unsure about. -->
