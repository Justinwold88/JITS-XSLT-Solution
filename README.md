# JITS-XSLT-Solution

**Justin Time Software XSLT Solution** — a memory-safe, zero-C **XSLT 1.0** and **XPath 1.0** engine written in pure Rust.

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license) [![Microsoft Edge Add-ons](https://img.shields.io/badge/Edge%20Add--ons-v1.0.0-0078D7?logo=microsoftedge&logoColor=white)](https://microsoftedge.microsoft.com/addons/detail/jits-xslt-toggle/obnaeoncppfdcjedeeolfechgkcakgmh)
[![Safety: forbid(unsafe_code)](https://img.shields.io/badge/unsafe-forbidden%20in%20core-brightgreen.svg)](docs/ARCHITECTURE.md)
[![W3C XSLT 1.0: 95.49%](https://img.shields.io/badge/W3C%20XSLT%201.0-95.49%25%20%28Phase%205%29-brightgreen.svg)](https://justinwold88.github.io/JITS-XSLT-Solution/)
[![Live Playground](https://img.shields.io/badge/WASM-Live%20Playground-blue.svg)](https://justinwold88.github.io/JITS-XSLT-Solution/playground.html)
[![Wiki](https://img.shields.io/badge/docs-GitHub%20Wiki-blueviolet.svg)](https://github.com/Justinwold88/JITS-XSLT-Solution/wiki)

## What It Does

`JITS-XSLT-Solution` provides one safe Rust core (`jits-xslt-tree`, `jits-xslt-xpath`, `jits-xslt-core`) exposed through thin front ends:

- **WASM browser engine, npm polyfill, MV3 extension & live playground (`jits-xslt-wasm`, `packages/jits-xslt-polyfill/`, `extensions/chromium/`)**: **222.5 KiB gzip-9** (`514.1 KiB` raw) pure-Rust WebAssembly XSLT 1.0 processor with drop-in `XSLTProcessor` polyfill, recursive same-origin async preloading, store-packaged Chrome/Edge MV3 extension (`230.0 KiB` ZIP), and a [live browser playground](https://justinwold88.github.io/JITS-XSLT-Solution/playground.html).
- **CLI & Security Scanner (`jits-xslt`)**: `xsltproc`-style command-line tool (`--stringparam`, `-o`, `--allow-external-resources`, `--max-output-bytes`) plus `jits-xslt scan` static XML/XSLT security scanner (SARIF 2.1.0 + GitHub Action).
- **Python binding (`crates/jits-xslt-py`)**: PyO3 `0.30` / maturin wheel binding for Python and `lxml` migration paths (MSRV 1.85).
- **C API (`crates/jits-xslt-c`)**: C11 FFI wrapper (`cdylib` + `staticlib`, `include/jits_xslt.h`) covering `libxslt`'s core transform workflow for drop-in C/distro adoption.

## Why It Exists

Browsers have begun removing built-in XSLT support due to memory-safety risks in `libxslt`, and `libxslt` itself lost its long-time maintainer in 2025. Existing browser workarounds compile the same C code to WebAssembly or target XSLT 3.0 in JavaScript without offering a native library. `JITS-XSLT-Solution` is built from scratch as a strict, memory-safe XSLT 1.0 replacement wherever XSLT still runs: websites, Linux distributions, Python/PHP pipelines, and XML publishing workflows (RSS/Atom, DocBook, TEI).

> **Authorship Policy**: All core engine code (`jits-xslt-tree`, `jits-xslt-xpath`, `jits-xslt-core`) is written directly by human authors (no AI-generated core logic), preserving technical integrity and eligibility for open-source public-interest funding (e.g., NLnet / NGI Zero).

## Architecture

![Four front ends share one safe XSLT and XPath core](docs/assets/architecture.png)

See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md), [`docs/adr/`](docs/adr/README.md), and the [project Wiki](https://github.com/Justinwold88/JITS-XSLT-Solution/wiki) for the full system design, data flow, XPath 1.0 & XSLT 1.0 engine notes, and Architecture Decision Records (ADR-0001 through ADR-0012).

## Current Status (Gates 1–4 + Phase 5 Conformance & Bindings Complete)

> **95%+ W3C XSLT 1.0 conformance achieved** on `main` (try the [live WASM playground](https://justinwold88.github.io/JITS-XSLT-Solution/playground.html) or view the [live conformance dashboard](https://justinwold88.github.io/JITS-XSLT-Solution/)):
> - **W3C XSLT 1.0 Conformance**: **1,777 / 1,861 (`95.49%`)** applicable tests passing (**`96.05%`** excluding 11 intentional security-policy DTD/XXE refusals under ADR-0002 / ADR-0004).
> - **`libxslt` Differential Parity**: **20 / 20 (`100.0%`)** canonical parity (`3` exact, `17` canonical).
> - **Native Speed vs. `xsltproc`**: **2.2× faster** (`28.56 ms` vs. `62.93 ms` total median across 20 corpus pairs via `scripts/benchmark.py`).
> - **WASM Footprint**: **514.1 KiB raw** (`526,482` B) / **222.5 KiB gzip-9** (`227,789` B) under `[profile.wasm-release]` + `wasm-opt -Oz`.
> - **XPath 1.0 Conformance**: **437 / 437 (`100.0%`)** with **988 / 988** `libxml2` corpus parity.
> - **Language Bindings**: Python (`crates/jits-xslt-py`, PyO3 `0.30`) and C11 FFI (`crates/jits-xslt-c`, `include/jits_xslt.h`) verified in CI.
> - **Memory Safety & Fuzzing**: `0` `unsafe` blocks across 4 core crates; **5** nightly `cargo-fuzz` targets (`parse_xml`, `parse_xpath`, `eval_xpath`, `compile_xslt`, `transform_xslt`) with zero crashes across 1M+ runs each, plus ready-to-submit OSS-Fuzz integration (`fuzz/oss-fuzz/`).

## Installation

### From Source (Rust 1.80+)

```bash
git clone https://github.com/Justinwold88/JITS-XSLT-Solution.git
cd JITS-XSLT-Solution
cargo build --workspace
```

### Run Quality Checks

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
cargo check --target wasm32-unknown-unknown -p jits-xslt-wasm
cargo run -p jits-xslt-conformance -- --min-pass-rate 90
python3 scripts/check_safety.py
```

The conformance command runs the XPath 1.0 suite and enforces the Gate 2 threshold (see [`tests/conformance/xpath/README.md`](tests/conformance/xpath/README.md)).

## Usage Examples

### Command Line (`jits-xslt`)

```bash
cargo run -p jits-xslt-cli -- --help
cargo run -p jits-xslt-cli -- stylesheet.xsl input.xml
cargo run -p jits-xslt-cli -- --stringparam title "Quarterly Report" -o report.html stylesheet.xsl input.xml
cargo run -p jits-xslt-cli -- --allow-external-resources stylesheet.xsl input.xml
```

### Rust Library (XSLT 1.0 — Available Now)

```rust
use jits_xslt_core::{EngineConfig, Stylesheet, TransformOptions};

let xsl = r#"
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="text"/>
  <xsl:param name="greeting" select="'Hello'"/>
  <xsl:template match="/name">
    <xsl:value-of select="$greeting"/>, <xsl:value-of select="."/>!
  </xsl:template>
</xsl:stylesheet>
"#;

let config = EngineConfig::secure_defaults();
let stylesheet = Stylesheet::compile(xsl, &config)?;
let options = TransformOptions::new().with_string_param("greeting", "Welcome");
let output = stylesheet.transform_with_options("<name>JITS</name>", &options)?;
assert_eq!(output.trim(), "Welcome, JITS!");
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

### Chrome / Microsoft Edge MV3 Extension (`extensions/chromium/`)

- **Microsoft Edge:** Install [JITS XSLT Toggle from Microsoft Edge Add-ons](https://microsoftedge.microsoft.com/addons/detail/jits-xslt-toggle/obnaeoncppfdcjedeeolfechgkcakgmh)
- **Google Chrome:** Submitted to the Chrome Web Store (pending review; manual MV3 ZIP available on the [v1.0.0 release](https://github.com/Justinwold88/JITS-XSLT-Solution/releases/tag/v1.0.0))


```bash
./scripts/build_extension_wasm.sh
```

Then load `extensions/chromium/` as an unpacked extension in `chrome://extensions` or `edge://extensions` to render `<?xml-stylesheet?>` XML/RSS documents with the pure-Rust WASM engine. See [`extensions/chromium/README.md`](extensions/chromium/README.md) for details.

### Drop-In Browser Polyfill (`packages/jits-xslt-polyfill/`)

```html
<script type="module" src="https://unpkg.com/jits-xslt-solution/polyfill.js"></script>
```

## Tech Stack

- **Core Engine**: Rust (2021 edition, MSRV 1.80), `#![forbid(unsafe_code)]`, arena-allocated XML tree, string interning, `OnceCell` per-transform `DocumentStore`
- **Bindings & Browser Front Ends**: `wasm-bindgen` (`wasm32-unknown-unknown`), Manifest V3 Chrome/Edge extension, PyO3 `0.30` Python bindings (`crates/jits-xslt-py`), C11 FFI (`crates/jits-xslt-c`)
- **Testing & Verification**: W3C/OASIS XSLT 1.0 conformance suite (`95.49%`), XPath 1.0 conformance suite (`100%`), canonical differential testing against `libxslt` (`xsltproc`) and `libxml2` (`lxml`), `cargo-fuzz` nightly fuzzing (5 targets) + OSS-Fuzz integration (`fuzz/oss-fuzz/`)
- **CI/CD & Security**: GitHub Actions, `rustfmt`, `clippy -D warnings`, `cargo-audit`, `cargo-deny`, Socket Security, Secret Scanning & Push Protection

## Roadmap

![Public launch at week 12, finished v1 at week 16](docs/assets/roadmap.png)

| Phase | Weeks | Gate / Target | Status |
| :--- | :--- | :--- | :--- |
| **1. Harness** | 1–2 | Public CI conformance pass rate & `libxslt` differential harness | **Passed** |
| **2. XPath 1.0** | 3–5 | 90%+ XPath conformance tests passing | **Passed** — `437 / 437` (`100%`) ([dashboard](https://justinwold88.github.io/JITS-XSLT-Solution/)) |
| **3. XSLT Core** | 6–9 | 80%+ W3C XSLT 1.0 suite passing & `libxslt` parity | **Passed** — `1,686 / 2,026` (`83.22%`), `20 / 20` (`100%`) `libxslt` parity |
| **4. WASM & Launch** | 10–12 | Drop-in `XSLTProcessor` npm polyfill, Chrome/Edge MV3 store bundle, live WASM playground, `libxslt` speed/size benchmarks | **Passed** — `222.5 KiB` gzip-9 WASM, `2.2×` faster than `xsltproc` ([playground](https://justinwold88.github.io/JITS-XSLT-Solution/playground.html)) |
| **5. Library v1** | 13–16 | 95%+ conformance, PyO3 Python package, `libxslt`-subset C API, OSS-Fuzz, v1.0.0 release | **In Progress** — `1,777 / 1,861` (`95.49%`) conformance, PyO3 + C API + OSS-Fuzz kit complete; release packaging next |

## Contributing

Contributions are welcome! Please read [`CONTRIBUTING.md`](CONTRIBUTING.md) before opening a pull request. All changes go through PRs against `main`, follow [Conventional Commits](https://www.conventionalcommits.org/), and every bug fix must include a regression test.

For security vulnerabilities, please follow [`SECURITY.md`](SECURITY.md) rather than opening a public issue.

## License

Dual-licensed under either of:

- Apache License, Version 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE))
- MIT License ([`LICENSE-MIT`](LICENSE-MIT))

at your option.
