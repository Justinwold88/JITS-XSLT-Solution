# ADR-0001: Arena-Allocated XML Tree with Integer Node IDs

- **Status**: Accepted
- **Date**: 2026-12-12

## Context
XPath 1.0 requires frequent upward/sideways traversal (`parent::`, `ancestor::`, `following-sibling::`) and constant document-order comparisons when sorting node-sets. Reference-counted pointers (`Rc<RefCell<Node>>`) add allocation overhead, risk reference cycles, complicate `Send`/`Sync`, and inflate WASM memory footprints.

## Decision
Represent parsed XML documents in `jits-xslt-tree` as flat arena vectors (`Vec<NodeData>`) addressed by compact `Copy` integer indices (`NodeId(u32)`). Store nodes in pre-order traversal order so document-order comparison between two nodes in the same document is a single integer comparison. Model namespace nodes explicitly alongside element/attribute/text/comment/PI nodes so the XPath `namespace::` axis does not require retrofitting later.

## Consequences
- Zero `unsafe` code required for cyclic parent/child/sibling links.
- O(1) document-order comparison within a document.
- Compact, cache-friendly layout that maps cleanly to linear WASM memory.
- Documents are immutable once built (matching XSLT 1.0's read-only source tree model).
