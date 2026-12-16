# Architecture Decision Records (ADRs)

This directory tracks major technical decisions for **JITS-XSLT-Solution**.

| ADR | Title | Status |
| :--- | :--- | :--- |
| [ADR-0001](0001-arena-xml-tree.md) | Arena-Allocated XML Tree with Integer Node IDs | Accepted |
| [ADR-0002](0002-xml-parser-trait-and-dtd.md) | Swappable Rust XML Parser Trait & Internal DTD Strategy | Accepted |
| [ADR-0003](0003-string-interning.md) | String Interning for Element, Attribute, and Namespace Names | Accepted |
| [ADR-0004](0004-libxslt-error-parity-and-security.md) | `libxslt` Error-Recovery Parity & Secure-by-Default Execution | Accepted |
| [ADR-0005](0005-sync-core-resource-loader.md) | Synchronous Core `ResourceLoader` Trait vs. Async Browser Fetch | Accepted |
| [ADR-0006](0006-multi-document-node-ref.md) | Multi-Document Node References (`NodeRef`) and `DocumentStore` | Accepted |
| [ADR-0007](0007-xslt-compiled-ir-and-patterns.md) | Compiled XSLT 1.0 Stylesheet IR and Bottom-Up Pattern Matching | Accepted |
| [ADR-0008](0008-xslt-runtime-result-tree-and-dispatch.md) | XSLT 1.0 Runtime Execution, Result Tree Construction, and Serialization | Accepted |
| [ADR-0009](0009-step-3-3-sorting-keys-numbering-formatting-whitespace-and-attribute-sets.md) | Step 3.3: Sorting, Keys, Numbering, Decimal Formatting, Source Whitespace, and Attribute Sets | Accepted |
| [ADR-0010](0010-step-3-4-document-functions-namespace-alias-html-meta-cli-and-gate-3.md) | Step 3.4: `document()`, `generate-id()`, `unparsed-entity-uri()`, `xsl:namespace-alias`, HTML §16.2 `<meta>`, CLI/Fuzz Polish, and Gate 3 | Accepted |
| [ADR-0011](0011-step-2b-namespace-fixup-and-key-conformance.md) | Step 2B: W3C XSLT 1.0 Conformance Push (88.49% to 95%+) | Accepted |
| [ADR-0012](0012-step-2c-conformance-to-95-percent.md) | Step 2C: Closing the Gap to 95.0%+ W3C XSLT 1.0 Conformance | Proposed |
