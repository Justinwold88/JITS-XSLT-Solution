# ADR-0010: Step 3.4 — `document()`, `generate-id()`, `unparsed-entity-uri()`, `xsl:namespace-alias`, HTML §16.2 `<meta>`, CLI/Fuzz Polish, and Gate 3

- **Status:** Accepted
- **Date:** 2026-12-15
- **Supersedes / Extends:** [ADR-0005](0005-sync-core-resource-loader.md), [ADR-0006](0006-multi-document-node-ref.md), [ADR-0008](0008-xslt-runtime-result-tree-and-dispatch.md), [ADR-0009](0009-step-3-3-sorting-keys-numbering-formatting-whitespace-and-attribute-sets.md)

## Context

Step 3.3 (PRs #36–#40) delivered sorting, keys, numbering, decimal formatting, source-tree whitespace stripping, attribute sets, canonical `libxslt` differential comparison, and live Chrome/Edge MV3 WASM execution:

- **W3C XSLT 1.0 applicable conformance:** **72.06%** (`1,460 / 2,026` passed; 566 failed) — **7.94 percentage points (~161 tests)** from Gate 3's **≥ 80%** threshold (`1,621 / 2,026`).
- **`libxslt` differential parity:** **95.00%** (`19 / 20` corpus cases matched: 3 exact, 16 canonical; all `20 / 20` exit `0`). The single remaining corpus diff (`01-rss2-feed.xsl`) is the XSLT 1.0 §16.2 HTML `<head>` `<meta http-equiv="Content-Type">` rule.
- **XPath 1.0 (Gate 2):** **100.00%** (`437 / 437`) and **100.0%** (`988 / 988`) corpus parity.

Step 3.4 closes out Phase 3 (Gate 3) by implementing the remaining XSLT 1.0 core functions and declarations, closing the single remaining corpus differential gap, upgrading `jits-xslt-cli` and nightly fuzzing, and verifying **≥ 80%** W3C XSLT 1.0 conformance.

## Decision

Implement Step 3.4 across six bounded milestones (M1–M6) while preserving `#![forbid(unsafe_code)]` in all core crates, MSRV **1.80.0**, and secure-by-default resource limits (`ADR-0004`).

### 1. Multi-Document Loading & Caching (`document()`, §12.1) — Milestone M1

- **Signature:** `document(object, node-set?) -> node-set`.
- **Base URI resolution:**
  - If the optional second argument (node-set) is supplied, resolve relative URI references against the base URI of the first node in document order of that node-set (using RFC 3986 §5.2 via `uri::resolve_relative_uri`).
  - Otherwise, if the first argument is a node-set, resolve each node's string-value relative to that node's own document base URI; if it is not a node-set, resolve its string-value relative to the stylesheet base URI.
- **Empty URI (`document("")`):**
  - Per §12.1, `document("")` resolves to the stylesheet document itself (the classic XSLT 1.0 embedded lookup-table idiom).
  - The compiled `Stylesheet` retains its stylesheet XML source (or parsed document) so `document("")` works even when `EngineConfig::allow_external_resources == false`.
- **Security & Caching:**
  - Any non-empty URI requires `EngineConfig::allow_external_resources == true`; otherwise return `XsltError::ExternalResourceDisabled(uri)` (never silent network/filesystem access).
  - Loaded documents are parsed with the same bounded `XmlParser` limits, have stylesheet `xsl:strip-space` / `xsl:preserve-space` rules applied, and are registered in `DocumentStore` (`ADR-0006`) keyed by resolved canonical URI.
  - Per-transform URI caching guarantees document identity: repeated calls to `document('a.xml')` return the same `DocId` and root `NodeRef`, so `generate-id()` and node-set deduplication/union semantics hold strictly.
  - Optional `#fragment` identifiers on URIs look up the matching ID element inside the loaded document when present.

### 2. Node Identity & Unparsed Entities (`generate-id()`, `unparsed-entity-uri()`, §12.4) — Milestone M2

- **`generate-id(node-set?)`:**
  - 0 arguments: uses the current context node.
  - 1 argument: converts to node-set; if empty, returns `""`; otherwise uses the first node in document order.
  - Emits a deterministic, valid ASCII XML NCName unique across every document in `DocumentStore` (primary source, `document()` targets, and result tree fragments), e.g. `id-d{doc_id}-n{node_id}` (using `DocId` + `NodeId` from `ADR-0006`).
  - Guaranteed stable across repeated invocations within the same transformation and distinct for every distinct node (including attributes, namespaces, text, comments, and PIs).
- **`unparsed-entity-uri(string)`:**
  - Looks up the named unparsed entity (`<!ENTITY name SYSTEM "..." NDATA ...>`) on the context node's owning document DTD metadata (already parsed by `jits-xslt-tree`).
  - Resolves relative system identifiers against the document's base URI if available; returns `""` when no matching unparsed entity exists.

### 3. `xsl:namespace-alias` & Transform Options / Top-Level Parameters (§7.1.1, §11.6) — Milestone M3

- **`xsl:namespace-alias`:**
  - Compile top-level `<xsl:namespace-alias stylesheet-prefix="..." result-prefix="..."/>` declarations (supporting `#default` for the default namespace).
  - Resolve conflicts by import precedence first, then document order (same rules as `xsl:output` scalars).
  - During result-tree construction for literal result elements and their attributes, rewrite any namespace URI matching `stylesheet-prefix`'s bound URI to `result-prefix`'s bound URI (and emit the corresponding namespace binding on the result element), enabling XSLT-generating-XSLT stylesheets.
- **Public Transform Options API:**
  - Add a non-breaking `TransformOptions<'a>` struct and `Stylesheet::transform_with_options(&self, xml: &str, options: &TransformOptions<'_>) -> Result<String, XsltError>` (plus `transform_to_bytes_with_options`), carrying:
    - `base_uri: Option<&'a str>` (source document base URI),
    - `loader: &'a dyn ResourceLoader` (defaults to `&NoopResourceLoader`),
    - `params: BTreeMap<ExpandedQName, Value>` (or string/value parameter bindings overriding top-level `<xsl:param>` defaults).
  - Existing `Stylesheet::transform` and `Stylesheet::transform_to_bytes` delegate directly to `TransformOptions::default()`.

### 4. HTML §16.2 `<head>` `<meta>` Injection & Output Encodings — Milestone M4

- **HTML `<head>` `<meta http-equiv="Content-Type">` (§16.2):**
  - When `OutputMethod::Html` serializes a `<head>` element (ASCII case-insensitive, no namespace), emit `<meta http-equiv="Content-Type" content="{media_type}; charset={encoding}">` immediately after the `<head>` start tag (defaulting `media_type` to `text/html` and `encoding` to `UTF-8`), matching `libxslt`/`xsltproc` and unlocking **20 / 20 (100%)** corpus differential parity (`01-rss2-feed.xsl`).
- **Additional Output Encodings (§16.1):**
  - Support `UTF-8` (default), `US-ASCII`, and `ISO-8859-1` (case-insensitive) in `serialize.rs`: represent characters outside the target encoding's single-byte range as XML/HTML numeric character references (`&#x...;` or `&#...;`) while keeping valid UTF-8 Rust `String` output for `transform()` and exact target-encoded bytes for `transform_to_bytes()`.

### 5. `jits-xslt-cli` Polish & `transform_xslt` Fuzz Target — Milestone M5

- **`jits-xslt-cli` (`xsltproc`-compatible ergonomics):**
  - `--stringparam <name> <value>`: pass top-level string parameters (repeatable).
  - `-o <path>` / `--output <path>`: write serialized output to a file instead of stdout.
  - `--allow-external-resources`: opt-in flag enabling a bounded filesystem `ResourceLoader` anchored to the stylesheet/input directory for `xsl:include`, `xsl:import`, and `document()`.
  - `--max-output-bytes <n>`: override the default 32 MiB output cap.
- **Nightly Fuzzing (`fuzz/`):**
  - Add `fuzz/fuzz_targets/transform_xslt.rs` splitting fuzz bytes into `(xsl, xml)` and running `Stylesheet::compile` + `transform` under tight `EngineConfig` bounds (`max_recursion_depth: 32`, `max_output_bytes: 65_536`, `allow_external_resources: false`).
  - Register `transform_xslt` in `fuzz/Cargo.toml` and `.github/workflows/fuzz-nightly.yml`.

### 6. Gate 3 Conformance Verification (≥ 80% W3C XSLT 1.0) — Milestone M6

- Upgrade `scripts/conformance.py` to evaluate `<assert>` (XPath 1.0 assertions against canonicalized result XML using the already-pinned `lxml` in `conformance.yml`) and `<assert-serialization>` where applicable, removing artificial harness false-negatives while remaining strictly conservative on XPath 2.0/3.0 expressions.
- Land targeted W3C failure-cluster fixes (e.g., `document()`, `generate-id()`, `xsl:namespace-alias`, `ISO-8859-1` encoding, and remaining `insn`/`decl`/`expr` edge cases) to clear **≥ 80% applicable W3C XSLT 1.0 conformance** (`≥ 1,621 / 2,026`) and **100% (`20 / 20`)** `libxslt` differential parity.

## Milestone Plan

| Milestone | Scope | Primary Files | Gate 3 Impact |
| :--- | :--- | :--- | :--- |
| **M1** | `document()` + URI cache + `document("")` | `eval.rs`, `compile.rs`, `lib.rs` | Unlocks W3C `document()` suites (`select-5001`+) |
| **M2** | `generate-id()` & `unparsed-entity-uri()` | `eval.rs` | Unlocks W3C `fn` identity & DTD entity suites |
| **M3** | `xsl:namespace-alias` + `TransformOptions` / top-level params | `compile.rs`, `eval.rs`, `lib.rs` | Unlocks XSLT-generating-XSLT & CLI/WASM params |
| **M4** | HTML §16.2 `<head>` `<meta>` + `US-ASCII`/`ISO-8859-1` | `serialize.rs` | **20 / 20 (100%)** corpus differential parity + `select-6101` |
| **M5** | `jits-xslt-cli` flags + `transform_xslt` fuzz target | `jits-xslt-cli`, `fuzz/`, `.github/workflows/fuzz-nightly.yml` | Gate 3 CLI & fuzzing exit criteria |
| **M6** | W3C harness `<assert>` support + edge-case polish | `scripts/conformance.py`, `jits-xslt-core` | Clears **≥ 80%** W3C XSLT 1.0 Gate 3 |

## Consequences

- **Positive:** Completes the full XSLT 1.0 core feature set, achieves 100% canonical differential parity on the 20-stylesheet real-world corpus, adds `xsltproc`-style CLI ergonomics and end-to-end transform fuzzing, and clears Gate 3 (≥ 80% W3C XSLT 1.0).
- **Security:** `document()` remains locked down by default (`allow_external_resources: false`), while `document("")` safely exposes only the already-compiled stylesheet without touching the network or filesystem.
- **Authorship:** All core engine changes (`jits-xslt-core`) remain human-authored by Justin for NLnet / NGI Zero eligibility.
