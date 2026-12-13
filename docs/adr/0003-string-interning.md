# ADR-0003: String Interning for Element, Attribute, and Namespace Names

- **Status**: Accepted
- **Date**: 2026-12-12

## Context
XPath evaluation and XSLT template matching repeatedly compare element local names, attribute names, and namespace URIs across thousands of nodes. Repeated heap allocations and byte-slice comparisons dominate runtime on real-world stylesheets (DocBook, TEI, large feeds).

## Decision
Intern element names, attribute names, prefixes, and namespace URIs into a `Symbol` (`u32`) table owned by the arena/context. Expanded names (`(NamespaceId, LocalNameId)`) compare as pairs of integers.

## Consequences
- Fast O(1) name equality checks in XPath node tests and XSLT pattern matching.
- Lower memory usage for repetitive XML documents and smaller WASM heap pressure.
- Requires passing or merging interners when evaluating multi-document `document()` queries.
