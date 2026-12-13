# Devlog #1: Why I'm Writing a Memory-Safe XSLT 1.0 Engine in Rust

**Date**: December 12, 2026  
**Repo**: [Justinwold88/JITS-XSLT-Solution](https://github.com/Justinwold88/JITS-XSLT-Solution)  
**Live Conformance Dashboard**: [justinwold88.github.io/JITS-XSLT-Solution](https://justinwold88.github.io/JITS-XSLT-Solution/) *(currently 0.0% — by design)*

## The Gap

Browsers are removing built-in XSLT support because the C library underneath it—`libxslt`—is a long-standing memory-safety surface whose maintainer stepped down in 2025. Chrome turned native XSLT off on Stable in Chrome 158 (November 2026), with full removal scheduled for Chrome 176 (August 2027), and Firefox and WebKit have signaled the same direction.

That browser decision is made, and I'm not trying to reverse it. The real problem is that **XSLT 1.0 hasn't gone away**: RSS and Atom feeds, XML sitemaps, DocBook and TEI publishing pipelines, government and legal archives, Python (`lxml`), PHP, and Linux distros still depend on it every day. Today, if you want to keep running XSLT 1.0, your choices are:

- **`libxslt` in C** (or compiled to WebAssembly as a sandboxed C polyfill),
- **JavaScript-only polyfills** that don't help native CLI, Python, or distro users, or
- **XSLT 3.0 engines** that are heavier or built around a different data model.

There is still no memory-safe, zero-C, strictly conformant XSLT 1.0 engine that ships both as a drop-in browser WASM polyfill and as a native library. That is what I'm building with **JITS-XSLT-Solution**.

## Testing First, Engine Second

Before writing a single line of XPath or XSLT evaluation logic, I spent Week 1 building the verification spine:

- A 5-crate Rust workspace (`jits-xslt-tree`, `jits-xslt-xpath`, `jits-xslt-core`, `jits-xslt-cli`, `jits-xslt-wasm`) with `#![forbid(unsafe_code)]` enforced on the core crates.
- Automated CI running `rustfmt`, `clippy -D warnings`, `cargo test`, `wasm32-unknown-unknown` builds, `cargo-deny`, and `cargo-audit` on every pull request.
- A public conformance dashboard updated automatically from `main` against the applicable XSLT 1.0 subset of the W3C test collection, plus a differential harness comparing output directly against `xsltproc` (`libxslt`) across 20 real-world stylesheets.
- Three `cargo-fuzz` targets (`parse_xml`, `parse_xpath`, `compile_xslt`) wired up from Day 1.

Right now the dashboard reads **0.0%**. That's intentional: every percentage point from here on is measured automatically, never hand-waved.

## Architecture Decisions Up Front

I documented the first five Architecture Decision Records in [`docs/adr/`](../adr/README.md):

1. **Arena-allocated XML tree** with compact `u32` node IDs for O(1) document-order comparisons and zero reference-counting cycles.
2. **Swappable Rust XML parser trait** designed to surface internal DTD metadata (`ID` attributes, default attributes, internal entities) while keeping external entities strictly disabled.
3. **String interning** for element, attribute, and namespace names so XPath matching compares integers instead of strings.
4. **Secure defaults + `libxslt` error-recovery parity**, with external resource loading disabled by default and bounded recursion/output limits.
5. **Synchronous core `ResourceLoader` trait**, keeping the WASM core small and async-runtime-free while the browser polyfill handles `fetch()` preloading.

Every line of the core engine will be written by hand—both for deep ownership of the spec edge cases and to stay eligible for public-interest open-source grants like NLnet / NGI Zero.

## What's Next (Weeks 3–5)

Phase 2 begins next: implementing the arena tree, XML parser integration, and full XPath 1.0 parser, axes, predicates, and core function library, targeting **90%+ XPath conformance** at Gate 2. Follow the progress—and watch the pass rate climb from zero—on the [GitHub repo](https://github.com/Justinwold88/JITS-XSLT-Solution) and [live dashboard](https://justinwold88.github.io/JITS-XSLT-Solution/).
