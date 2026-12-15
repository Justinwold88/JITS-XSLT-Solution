# Architecture — JITS-XSLT-Solution

## Overview

**JITS-XSLT-Solution** is organized as a single Rust Cargo workspace with a small, `#![forbid(unsafe_code)]` core and thin front-end wrappers. Every conformance fix lands once in the core and immediately benefits the browser WASM polyfill, the Chrome/Edge Manifest V3 toggle extension (`extensions/chromium/`), the CLI, the Python binding, and the C API.

![Four front ends share one safe XSLT and XPath core](assets/architecture.png)

## Crate & Component Boundaries

| Crate / Component | Layer | `unsafe` Policy | Responsibility |
| :--- | :--- | :--- | :--- |
| `jits-xslt-tree` | Foundation | Forbidden | Arena-allocated XML tree, integer `NodeId`s, string interning, namespace nodes, document order, and parser trait. |
| `jits-xslt-xpath` | Engine | Forbidden | XPath 1.0 lexer/parser, compiled expression evaluator, multi-document `DocumentStore` / `NodeRef`, axes, predicates, and core function library. |
| `jits-xslt-core` | Engine | Forbidden | Stylesheet compiler (`avt`, `uri`, `pattern`, `compile` per `ADR-0007`), `ResultBuilder` and runtime evaluator (`ADR-0008`), synchronous `ResourceLoader` trait, and bounded XML/HTML/text serializers. |
| `jits-xslt-cli` | Front end | Forbidden | `xsltproc`-style command-line interface and filesystem `ResourceLoader` implementation. |
| `jits-xslt-wasm` | Front end | Scoped to `wasm-bindgen` glue | `wasm-bindgen` exports powering the drop-in browser `XSLTProcessor` polyfill. |
| `extensions/chromium/` | Front end (JS/MV3) | N/A | Lightweight Chrome/Edge Manifest V3 toggle extension shell (global and per-site toggles, `'wasm-unsafe-eval'` CSP, `<?xml-stylesheet?>` detection, enterprise `managed_schema.json`), developed side-by-side with Phase 3. |
| `jits-xslt-conformance` | Test tooling (not published) | Forbidden | Conformance runner: loads declarative suites (`tests/conformance/xpath`, expanding to XSLT in Gate 3), evaluates every case, writes the dashboard's JSON report, and enforces CI pass-rate gates. |
| `jits-xslt-py` *(Phase 5)* | Front end | Scoped to PyO3 | Python package targeting `lxml` / Python XSLT users. |
| `jits-xslt-c` *(Phase 5)* | Front end | Scoped to FFI | C ABI covering `libxslt`'s most-used entry points. |

## Data Flow

1. **Parse**: Raw XML input and XSLT stylesheet bytes are parsed through the `XmlParser` trait (`xml` v1.4.0) into immutable arena-backed `Document` trees (`jits-xslt-tree`) with interned names, DTD metadata, and explicit namespace nodes.
2. **Compile Once (`ADR-0007`)**: `jits-xslt-core` compiles the stylesheet `Document` into an immutable `Stylesheet` IR with pre-parsed XPath expressions, compiled AVTs, bottom-up match patterns, import-precedence-ordered template rules, merged `<xsl:output>` profiles (`OutputProfile`), §2.5 forwards-compatible markers, and `xsl:key` definitions.
3. **Evaluate Many (`ADR-0008`)**: `Stylesheet::transform_to_bytes` (wrapped by UTF-8 `transform`) runs template dispatch against a `DocumentStore` (`DocId(0)` primary source plus result tree fragments isolated as `RuntimeValue::ResultTreeFragment`), constructs the output tree through `ResultBuilder` (pending start-tag attribute buffering, `disable-output-escaping` side table, namespace fixup, eager `max_output_bytes` limits), and serializes bounded `xml`, `html`, or `text` bytes.
4. **Resource Loading (`ADR-0005`)**: External documents (`document()`, `xsl:include`, `xsl:import`) are routed through a synchronous `ResourceLoader` trait with RFC 3986 URI resolution that is **disabled by default** (`NoopResourceLoader`) and opted in by the host front end.

## Security Boundaries

- External DTDs and external entity expansion are never enabled (prevents XXE and entity-expansion DoS).
- `EngineConfig::secure_defaults()` disables external resource loading and enforces maximum document size, node count, recursion depth, and output byte limits.
- Continuous fuzzing (`cargo-fuzz` locally and OSS-Fuzz post-launch) targets XML parsing, XPath parsing/evaluation, and XSLT compilation/execution.

## Verification and Gates

Each phase ends at a gate that CI measures. The public dashboard (<https://justinwold88.github.io/JITS-XSLT-Solution/>) is rebuilt by `.github/workflows/conformance.yml` on every push to `main` and once a day.

- **Gate 2, XPath 1.0 (passed)**: `tests/conformance/xpath` holds 437 declarative cases mapped to the sections of the XPath 1.0 Recommendation (§2 location paths, §3 expressions, §4 core functions, §5 data model, plus errors and resource limits). `jits-xslt-conformance` passes 437/437 (100%) on every pull request and push to `main`, failing CI below 90% overall or per section.
- **libxml2 differential**: `scripts/diff_xpath_libxml2.py` compares every case, and every pure XPath expression of the 20 real-world corpus stylesheets (988/988 matching), with libxml2 through a hash-pinned `lxml`. Every suite difference must be listed in `tests/conformance/xpath/known_libxml2_divergences.json` with the rule of the Recommendation that libxml2 breaks; an unlisted difference, a stale entry, or another libxml2 version fails CI.
- **Phase 3, XSLT 1.0 (in progress)**: Step 3.1 stylesheet compilation and pattern matching are merged on `main` (20/20 real-world corpus stylesheets compiling cleanly in `compile_corpus.rs`), and the 16-case Step 3.2 runtime acceptance matrix (`tests/runtime_step3_2.rs`) is in place as the TDD baseline for `ADR-0008`.
- **Gates 3 to 5, XSLT**: the XSLT 1.0 subset of the W3C/OASIS XSLT test collection (≥ 80% at Gate 3, ≥ 95% at v1) and the `libxslt` (`xsltproc`) differential harness over the same corpus.

## Architecture Decision Records

All major design trade-offs are tracked in [`docs/adr/`](adr/README.md) (`ADR-0001` through `ADR-0008`).
