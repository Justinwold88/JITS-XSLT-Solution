# JITS-XSLT-Solution

**Justin Time Software XSLT Solution** — a memory-safe, zero-C **XSLT 1.0** and **XPath 1.0** engine written in pure Rust.

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Safety: forbid(unsafe_code)](https://img.shields.io/badge/unsafe-forbidden%20in%20core-brightgreen.svg)](docs/ARCHITECTURE.md)
[![Status: Phase 3 - XSLT Core](https://img.shields.io/badge/phase-3%20%28XSLT%20Core%29-informational.svg)](#roadmap)
[![Wiki](https://img.shields.io/badge/docs-GitHub%20Wiki-blueviolet.svg)](https://github.com/Justinwold88/JITS-XSLT-Solution/wiki)

## What It Does

`JITS-XSLT-Solution` provides one safe Rust core (`jits-xslt-tree`, `jits-xslt-xpath`, `jits-xslt-core`) exposed through four thin front ends:

- **WASM browser polyfill (`jits-xslt-wasm`)**: drop-in `XSLTProcessor` replacement for styling raw XML pages without C code.
- **CLI (`jits-xslt`)**: `xsltproc`-style command-line tool for scripts, publishing pipelines, and CI.
- **Python binding** *(v1 / Weeks 13–16)*: PyO3 package for Python and `lxml` migration paths.
- **C API** *(v1 / Weeks 13–16)*: subset of `libxslt`'s most-used calls for drop-in C/distro adoption.

## Why It Exists

Browsers have begun removing built-in XSLT support due to memory-safety risks in `libxslt`, and `libxslt` itself lost its long-time maintainer in 2025. Existing browser workarounds compile the same C code to WebAssembly or target XSLT 3.0 in JavaScript without offering a native library. `JITS-XSLT-Solution` is built from scratch as a strict, memory-safe XSLT 1.0 replacement wherever XSLT still runs: websites, Linux distributions, Python/PHP pipelines, and XML publishing workflows (RSS/Atom, DocBook, TEI).

> **Authorship Policy**: All core engine code (`jits-xslt-tree`, `jits-xslt-xpath`, `jits-xslt-core`) is written directly by human authors (no AI-generated core logic), preserving technical integrity and eligibility for open-source public-interest funding (e.g., NLnet / NGI Zero).

## Architecture

![Four front ends share one safe XSLT and XPath core](docs/assets/architecture.png)

See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md), [`docs/adr/`](docs/adr/README.md), and the [project Wiki](https://github.com/Justinwold88/JITS-XSLT-Solution/wiki) for the full system design, data flow, XPath 1.0 engine notes, and Architecture Decision Records.

## Installation

> **Early Development**: Phases 1 (Harness & Workspace) and 2 (XPath 1.0) are complete, and the XPath 1.0 engine has passed Gate 2 at **437 / 437 (100%)** on the conformance suite with **988 / 988** corpus parity against `libxml2` (see the [live conformance dashboard](https://justinwold88.github.io/JITS-XSLT-Solution/)). XSLT evaluation is stubbed until Phase 3 (XSLT Core).

### From Source (Rust 1.80+)

```bash
git clone https://github.com/Justinwold88/JITS-XSLT-Solution.git
cd JITS-XSLT-Solution
cargo build --workspace
```

### Run Quality Checks

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check --target wasm32-unknown-unknown -p jits-xslt-wasm
cargo run -p jits-xslt-conformance -- --min-pass-rate 90
```

The last command runs the XPath 1.0 conformance suite and checks the Gate 2 threshold. The suite, its case format and the comparison with libxml2 are described in [`tests/conformance/xpath/README.md`](tests/conformance/xpath/README.md).

## Usage Examples

### Command Line (`jits-xslt`)

```bash
cargo run -p jits-xslt-cli -- --help
cargo run -p jits-xslt-cli -- stylesheet.xsl input.xml
```

### Rust Library (XPath 1.0 — Available Now)

```rust
use jits_xslt_tree::{XmlParser, XmlRsParser};
use jits_xslt_xpath::{evaluate, parse, Context};

let xml = "<list><item id='1' name='one'/><item id='2' name='two'/></list>";
let doc = XmlRsParser::with_secure_defaults().parse(xml)?;
let expr = parse("//item[@id = '2']/@name")?;
let value = evaluate(&expr, &Context::new(&doc))?;
assert_eq!(value.to_string(&doc), "two");
```

### Rust Library (XSLT 1.0 — Phase 3)

```rust
use jits_xslt_core::{EngineConfig, Stylesheet};

let config = EngineConfig::secure_defaults();
assert!(!config.allow_external_resources);

// Stylesheet compilation and transformation land in Phase 3 (Weeks 6-9).
let _result = Stylesheet::compile("<xsl:stylesheet version=\"1.0\"/>", &config);
```

### Browser Polyfill *(Phase 4 — Weeks 10–12)*

```html
<script type="module" src="https://unpkg.com/jits-xslt-solution/polyfill.js"></script>
```

## Tech Stack

- **Core Engine**: Rust (2021 edition), `#![forbid(unsafe_code)]`, arena-allocated XML tree, string interning
- **WASM Front End**: `wasm-bindgen` targeting `wasm32-unknown-unknown`
- **Testing & Verification**: OASIS XSLT/XPath conformance suite, an XPath 1.0 conformance suite with a 90% CI gate, differential testing against `libxslt` (`xsltproc`) and libxml2's XPath (`lxml`), `proptest`, `cargo-fuzz` / OSS-Fuzz
- **CI/CD & Security**: GitHub Actions, `rustfmt`, `clippy -D warnings`, `cargo-audit`, `cargo-deny`, Secret Scanning & Push Protection

## Roadmap

![Public launch at week 12, finished v1 at week 16](docs/assets/roadmap.png)

| Phase | Weeks | Gate / Target | Status |
| :--- | :--- | :--- | :--- |
| **1. Harness** | 1–2 | Public CI conformance pass rate & `libxslt` differential harness | Passed |
| **2. XPath 1.0** | 3–5 | 90%+ XPath conformance tests passing | Passed — 437/437 (100%) ([dashboard](https://justinwold88.github.io/JITS-XSLT-Solution/)) |
| **3. XSLT Core** | 6–9 | 80%+ OASIS XSLT suite passing | Next |
| **4. WASM & Launch** | 10–12 | 90%+ conformance, live browser demo, speed/size benchmarks vs. `libxslt` WASM | Planned |
| **5. Library v1** | 13–16 | 95%+ conformance, PyO3 Python package, C API subset, OSS-Fuzz | Planned |

## Contributing

Contributions are welcome! Please read [`CONTRIBUTING.md`](CONTRIBUTING.md) before opening a pull request. All changes go through PRs against `main`, follow [Conventional Commits](https://www.conventionalcommits.org/), and every bug fix must include a regression test.

For security vulnerabilities, please follow [`SECURITY.md`](SECURITY.md) rather than opening a public issue.

## License

Dual-licensed under either of:

- Apache License, Version 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE))
- MIT License ([`LICENSE-MIT`](LICENSE-MIT))

at your option.
