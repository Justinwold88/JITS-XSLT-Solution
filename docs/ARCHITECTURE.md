# Architecture — JITS-XSLT-Solution

## Overview

**JITS-XSLT-Solution** is organized as a single Rust Cargo workspace with a small, `#![forbid(unsafe_code)]` core and thin front-end wrappers. Every conformance fix lands once in the core and immediately benefits the browser WASM polyfill, CLI, Python binding, and C API.

![Four front ends share one safe XSLT and XPath core](assets/architecture.png)

## Crate Boundaries

| Crate | Layer | `unsafe` Policy | Responsibility |
| :--- | :--- | :--- | :--- |
| `jits-xslt-tree` | Foundation | Forbidden | Arena-allocated XML tree, integer `NodeId`s, string interning, namespace nodes, document order, and parser trait. |
| `jits-xslt-xpath` | Engine | Forbidden | XPath 1.0 lexer/parser, compiled expression evaluator, axes, predicates, and core function library. |
| `jits-xslt-core` | Engine | Forbidden | Stylesheet compiler (pre-resolved names, `xsl:key` indexes, sorted template priorities), execution engine, resource loader trait, and XML/HTML/text serializers. |
| `jits-xslt-cli` | Front end | Forbidden | `xsltproc`-style command-line interface and filesystem `ResourceLoader` implementation. |
| `jits-xslt-wasm` | Front end | Scoped to `wasm-bindgen` glue | `wasm-bindgen` exports powering the drop-in browser `XSLTProcessor` polyfill. |
| `jits-xslt-conformance` | Test tooling (not published) | Forbidden | XPath 1.0 conformance runner: loads the declarative suite in `tests/conformance/xpath`, evaluates every case with `jits-xslt-xpath`, writes the dashboard's JSON report, and fails CI below a 90% pass rate. |
| `jits-xslt-py` *(Phase 5)* | Front end | Scoped to PyO3 | Python package targeting `lxml` / Python XSLT users. |
| `jits-xslt-c` *(Phase 5)* | Front end | Scoped to FFI | C ABI covering `libxslt`'s most-used entry points. |

## Data Flow

1. **Parse**: Raw XML input and XSLT stylesheet bytes are parsed through the `XmlParser` trait into immutable arena-backed `Document` trees (`jits-xslt-tree`) with interned names and explicit namespace nodes.
2. **Compile Once**: `jits-xslt-core` compiles the stylesheet `Document` into an optimized internal representation (`CompiledStylesheet`) with pre-parsed XPath expressions, pre-sorted template rules, and `xsl:key` definitions.
3. **Evaluate Many**: Applying a `CompiledStylesheet` to a source `Document` walks templates, evaluates XPath expressions via `jits-xslt-xpath`, lazily builds per-document key indexes, and streams output into the requested serialization method (`xml`, `html`, or `text`).
4. **Resource Loading**: External documents (`document()`, `xsl:include`, `xsl:import`) are routed through a synchronous `ResourceLoader` trait that is **disabled by default** (`NoopResourceLoader`) and opted in by the host front end.

## Security Boundaries

- External DTDs and external entity expansion are never enabled (prevents XXE and entity-expansion DoS).
- `EngineConfig::secure_defaults()` disables external resource loading and enforces maximum document size, node count, recursion depth, and output byte limits.
- Continuous fuzzing (`cargo-fuzz` locally and OSS-Fuzz post-launch) targets XML parsing, XPath parsing, and XSLT compilation/execution.

## Architecture Decision Records

All major design trade-offs are tracked in [`docs/adr/`](adr/README.md).
