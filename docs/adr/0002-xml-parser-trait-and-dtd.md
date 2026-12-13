# ADR-0002: Hardened `xml` (xml-rs) v1.4.0 Behind a Swappable `XmlParser` Trait

- **Status**: Accepted (Updated 2026-12-12: backend changed from `quick-xml` to `xml` v1.4.0)
- **Date**: 2026-12-12

## Context
Writing a full XML 1.0 parser from scratch is high-risk, while well-fuzzed Rust parsers exist (`quick-xml` and `xml-rs`). `quick-xml` uses zero-copy `&[u8]` slices (good for WASM size and speed), but it is permissive by default on several XML 1.0 well-formedness rules, does not expand internal entities, and its current release (0.42) needs Rust 1.86, above our 1.80 MSRV. `xml-rs`, published as the [`xml`](https://crates.io/crates/xml) crate since 1.0 (MIT, no dependencies, Rust 1.73+), checks well-formedness strictly and expands internal general entities with built-in limits, but it ignores `<!ATTLIST>` declarations (`ID`-typed attributes for XPath `id()`, default attributes).

## Decision
1. Place XML parsing behind the `XmlParser` trait in `jits-xslt-tree` so backends remain swappable.
2. Adopt **`xml` v1.4.0** (`xml = "1.4"` in the workspace) as the initial backend, wrapped by `XmlRsParser` in `crates/jits-xslt-tree/src/parser.rs`, paired with a mandatory **security & XML 1.0 strictness hardening layer**:
  - Hard limits (`ParserLimits::secure_defaults()`): max input bytes (16 MiB), max nesting depth (256), max node count (1,000,000, counting attribute and namespace nodes), max attributes per element (1,024), and a bounded internal entity expansion budget (`max_entity_expansion_depth` 10, `max_entity_expansion_length` 1 MiB).
  - An entity amplification budget: the total size of all text and attribute values may not exceed `max_entity_expansion_length` or 5× the input size (libxml2's factor), whichever is larger. Without entities, text can never exceed the input size, so this only stops entity blowups ("quadratic blowup").
  - Strict XML 1.0 well-formedness checks: single root element, duplicate attributes (including after namespace resolution), `--` inside comments, illegal XML 1.0 characters, and reserved `xml`/`xmlns` prefix rules. The `xml` crate enforces most of these itself; `DocumentBuilder` re-checks namespaces and duplicate expanded names.
  - External DTDs and external entities (`SYSTEM`/`PUBLIC`) strictly rejected (`ExternalDtdForbidden`, `ExternalEntityForbidden`). Nothing is ever fetched. Parameter entities are rejected as unsupported.
3. Read the internal DTD subset with a small scanner (`crates/jits-xslt-tree/src/dtd.rs`) that records:
  - `ID`-typed attributes (plus `xml:id`, as libxml2 does) for XPath `id()` (`Document::element_by_id`);
  - default and `#FIXED` attribute values, added to elements that omit them, and whitespace collapsing for tokenized types (XML 1.0 §3.3.3);
  - unparsed (`NDATA`) entities for XSLT `unparsed-entity-uri()` (`Document::unparsed_entity_uri`).
4. Continuously verify the hardening layer with an adversarial XML security suite (`tests/security/xml/`, run by `crates/jits-xslt-tree/tests/security_suite.rs`), a corpus test over every `corpus/*.xml` and `corpus/*.xsl` file, a static `#![forbid(unsafe_code)]` CI guard (`scripts/check_safety.py`), and nightly `cargo-fuzz` runs.

### `xml` v1.4.0 quirks handled in the adapter
- **Entity references inside attribute values**: the crate pastes an entity's replacement text into the value as-is, without expanding references inside it or normalizing its whitespace. When a raw attribute value references a DTD entity, `XmlRsParser` finds the start tag in the source text and recomputes the value per XML 1.0 §3.3.3.
- **`max_entity_expansion_depth` counts expansions, not depth**: the crate counts every expansion made while expanding one top-level reference, siblings included. With the default of 10, an entity whose text uses 10 or more entity references in total is rejected.
- **Counter overflow at 255**: the crate stores that counter in a `u8` that overflows at 255 (a panic in debug builds, a silently disabled check in release builds), so `XmlRsParser` clamps the setting to 254 (`MAX_ENTITY_EXPANSION_DEPTH`).
- **Encoding**: `XmlParser::parse(&str)` forces UTF-8 so an `encoding="..."` declaration cannot re-decode already-decoded text. `XmlRsParser::parse_bytes(&[u8])` lets the crate honor byte-order marks and declared encodings.

### Known gaps
- Defaulted `xmlns` attributes declared in the DTD are not applied.
- Parameter entities are unsupported.
- Documents that reference an external DTD (for example XHTML with a `PUBLIC` doctype) are rejected rather than parsed with the reference ignored.

## Consequences
- Strict XML 1.0 well-formedness from a mature parser, with no dependencies and within our MSRV.
- Slower parsing than `quick-xml`; the `XmlParser` trait keeps a later swap cheap if benchmarks require it.
- Every security invariant is enforced automatically in CI and nightly fuzzing.
