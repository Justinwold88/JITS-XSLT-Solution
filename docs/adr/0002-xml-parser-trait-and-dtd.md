# ADR-0002: Swappable Rust XML Parser Trait & Internal DTD Strategy

- **Status**: Accepted
- **Date**: 2026-12-12

## Context
Writing a full XML 1.0 parser from scratch is high-risk and time-consuming, while well-fuzzed Rust parsers exist (`quick-xml` and `xml-rs`, the latter adopted by Chrome for non-XSLT XML parsing). However, neither crate expands internal DTD subsets (entity declarations, `ID`-typed attributes for XPath `id()`, or default attributes) out of the box, which parts of the OASIS XSLT conformance suite exercise.

## Decision
Place the XML parser behind a small internal `XmlParser` trait in `jits-xslt-tree`. Start with an existing, well-fuzzed Rust parser while designing the trait to surface DTD metadata (internal entity maps, `ID` attributes, default attributes) so a lightweight internal-DTD pass can be added without refactoring the tree or XPath engine, and the underlying parser can be swapped later if benchmarks or conformance require it.

## Consequences
- Faster path to Gate 2 (XPath 1.0) without sacrificing long-term parser flexibility.
- External DTDs and external entities remain strictly disabled at the parser boundary.
