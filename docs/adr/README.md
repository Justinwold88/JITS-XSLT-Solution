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
