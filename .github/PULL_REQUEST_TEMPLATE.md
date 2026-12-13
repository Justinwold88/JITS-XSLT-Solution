## Summary
<!-- Explain what changed and why. -->

## Linked Issue(s)
<!-- e.g., Closes #12 -->

## Verification & Testing
- [ ] `cargo fmt --check` passes
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes
- [ ] `cargo test --workspace` passes
- [ ] `cargo check --target wasm32-unknown-unknown -p jits-xslt-wasm` passes
- [ ] If this is a `fix:`, a regression test that fails before the fix is included
- [ ] Core crate changes (`tree`, `xpath`, `core`) are human-authored and `#![forbid(unsafe_code)]` remains intact

## Conformance / Benchmark Impact (if applicable)
<!-- Paste pass-rate delta, benchmark diff, or screenshots if relevant. -->
