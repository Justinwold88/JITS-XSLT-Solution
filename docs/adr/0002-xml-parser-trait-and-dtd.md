# ADR-0002: Hardened `quick-xml` Behind a Swappable `XmlParser` Trait

- **Status**: Accepted (Updated 2026-12-12)
- **Date**: 2026-12-12

## Context
Writing a full XML 1.0 parser from scratch is high-risk, while well-fuzzed Rust parsers exist (`quick-xml` and `xml-rs`). `quick-xml` enforces `#![forbid(unsafe_code)]` and uses zero-copy `&[u8]` slices (ideal for WASM size and speed targets), but is permissive by default on several XML 1.0 well-formedness rules and does not expand internal DTD subsets (`<!ENTITY>`, `<!ATTLIST>`, `ID`-typed attributes for XPath `id()`).

## Decision
1. Place XML parsing behind the `XmlParser` trait in `jits-xslt-tree` so backends remain swappable.
2. Adopt **`quick-xml`** as the initial backend, paired with a mandatory **security & XML 1.0 strictness hardening layer** inside `jits-xslt-tree`:
   - Hard limits (`ParserLimits`): max input bytes, max nesting depth, max node count, max attributes per element, and bounded internal entity expansion budget.
   - Strict XML 1.0 well-formedness checks: single root element, duplicate attributes (including after namespace resolution), `--` inside comments, illegal XML 1.0 control characters, and reserved `xml`/`xmlns` prefix rules.
   - External DTDs and external entities (`SYSTEM`/`PUBLIC`) strictly rejected.
3. Continuously verify the hardening layer with an adversarial XML security suite (`tests/security/xml/`), a static `#![forbid(unsafe_code)]` CI guard (`scripts/check_safety.py`), and nightly `cargo-fuzz` runs.

## Consequences
- Zero-copy performance and minimal WASM footprint without sacrificing strict XML 1.0 security.
- Every security invariant is enforced automatically in CI and nightly fuzzing.
