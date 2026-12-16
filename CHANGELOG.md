# Changelog

All notable changes to **JITS-XSLT-Solution** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.0.0] - 2026-12-15

First stable release of **JITS-XSLT-Solution** — a memory-safe, zero-C **XSLT 1.0** and **XPath 1.0** engine written in pure Rust (`#![forbid(unsafe_code)]` across all core crates).

### Highlights
- **W3C XSLT 1.0 Conformance**: **95.49%** (`1,777 / 1,861` applicable tests passing; **96.05%** excluding 11 intentional DTD/XXE security-policy refusals under ADR-0002 / ADR-0004).
- **W3C XPath 1.0 Conformance**: **100.0%** (`437 / 437` cases across all 5 sections) with **988 / 988** `libxml2` corpus parity.
- **`libxslt` Differential Parity**: **100.0%** (`20 / 20` canonical parity across the real-world corpus) and **2.2× faster than `xsltproc`** (`28.56 ms` vs. `62.93 ms` total median).
- **Zero-C WASM Footprint**: **514.1 KiB raw / 222.5 KiB gzip-9** under `[profile.wasm-release]` + `wasm-opt -Oz`.

### Added
- **Core Rust Crates (`jits-xslt-tree`, `jits-xslt-xpath`, `jits-xslt-core`)**:
  - Arena-allocated XML/XPath data model with string interning, multi-document `NodeRef` / `DocumentStore`, and hardened `xml` v1.4.0 parsing with bounded internal DTD entity expansion and XXE blocking by default.
  - Complete XPath 1.0 lexer, recursive-descent parser, 13-axis evaluator, all 27 core functions, and bounded step/depth/node-set/text budgets.
  - Complete XSLT 1.0 compiler, bottom-up pattern matcher, runtime evaluator, `xsl:sort`, `xsl:key`/`key()`, `xsl:number`, `xsl:decimal-format`/`format-number()`, `xsl:strip-space`/`preserve-space`, `xsl:attribute-set`, `document()`, `generate-id()`, `unparsed-entity-uri()`, `xsl:namespace-alias`, `xsl:fallback` & `extension-element-prefixes`, `TransformOptions::message_handler`, and bounded XML/HTML/Text serializers.
- **CLI & Static Security Scanner (`jits-xslt-cli`)**:
  - `xsltproc`-style CLI (`--stringparam`, `-o`, `--allow-external-resources`, `--max-output-bytes`).
  - `jits-xslt scan` static XML/XSLT security scanner with SARIF 2.1.0 output and composite GitHub Action.
- **Browser & WebAssembly Front Ends**:
  - `jits-xslt-wasm` (`wasm-bindgen`), drop-in `packages/jits-xslt-polyfill/` npm `XSLTProcessor` polyfill with recursive same-origin async preloader, Chrome/Edge MV3 toggle extension (`extensions/chromium/`), and live GitHub Pages WASM playground.
- **Language Bindings**:
  - Python bindings (`crates/jits-xslt-py`, PyO3 `0.30` + maturin, MSRV 1.85).
  - C11 FFI library (`crates/jits-xslt-c`, `cdylib` + `staticlib`, `include/jits_xslt.h`).
- **Continuous Fuzzing & Security**:
  - 5 nightly `cargo-fuzz` / libFuzzer targets (`parse_xml`, `parse_xpath`, `eval_xpath`, `compile_xslt`, `transform_xslt`) plus Google OSS-Fuzz integration (`fuzz/oss-fuzz/`, upstream `google/oss-fuzz#16819`).
  - Live GitHub Pages conformance dashboard with Intentional Security Policy Refusals reporting.
