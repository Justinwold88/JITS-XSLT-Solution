# ADR-0006: Multi-Document Node References (`NodeRef`) and `DocumentStore`

- **Status**: Accepted
- **Date**: 2026-12-13

## Context

In XPath 1.0 evaluated standalone, every node in a node-set comes from a single `Document`, so `Value::NodeSet(Vec<NodeId>)` is sufficient. In XSLT 1.0, however, the `document()` function loads additional XML documents during transformation, and a single XPath node-set can contain nodes from multiple documents at once (for example, `document('a.xml')//item | //item`).

Because each `Document` in `jits-xslt-tree` owns its own flat node arena and its own string `Interner` (ADR-0001, ADR-0003), a bare `NodeId` cannot identify which document a node belongs to. Waiting until Phase 3 to retrofit multi-document support would require a breaking rewrite across `Value`, `Context`, `eval.rs`, and all 27 core XPath functions (Step 2.5).

## Decision

1. **Identity (`DocId` and `NodeRef`)**: Add `DocId(pub u32)` (with `DocId::PRIMARY = DocId(0)`) and `NodeRef { pub doc: DocId, pub node: NodeId }` in `jits-xslt-tree/src/store.rs`. `NodeRef` is `Copy`, 8 bytes, and implements `Ord` by comparing `doc` first and `node` second.
2. **Deterministic cross-document order**: Node-sets (`Value::NodeSet(Vec<NodeRef>)`) are sorted and deduplicated in `NodeRef` order (`(DocId, NodeId)`). Within a single document this matches XML document order (ADR-0001); across documents it provides a consistent, deterministic total order throughout an evaluation (matching XSLT 1.0 §12.1 and .NET's `XsltContext.CompareDocument`).
3. **Storage abstraction (`DocumentStore` and `DocumentPool`)**: Define a `DocumentStore` trait with `fn document(&self, id: DocId) -> Option<&Document>`.
   - Implement `DocumentStore` directly for `Document` as a store of one (`DocId::PRIMARY`), keeping single-document APIs (`Context::new(&doc)`, `value.to_string(&doc)`) zero-overhead and unchanged.
   - Provide `DocumentPool` (`Vec<Document>`) for multi-document evaluation and tests.
4. **Evaluator boundaries**:
   - `jits-xslt-xpath::axes` stays single-document (`NodeId` within one `Document`).
   - `eval.rs` starts absolute location paths (`/`) at `NodeRef::new(ctx.node().doc, NodeId::ROOT)`, prepares `NodeMatcher` per document (since each `Document` has its own `Interner`), and guards against out-of-store `NodeRef`s eagerly in `Context::with_documents` and `Context::with_node`.

## Consequences

- **Positive**:
  - Zero `unsafe` code and no cross-document lifetime entanglement (`NodeRef` is a plain 8-byte `Copy` handle).
  - Single-document callers pay no extra allocation or boilerplate.
  - Step 2.5 (`id()`, `count()`, `name()`, `local-name()`, `namespace-uri()`) and Phase 3 (`document()`) build directly on `NodeRef` and `DocumentStore` without a breaking refactor.
- **Trade-offs**:
  - `StepTest` resolves `NodeMatcher` per document encountered in a step, because `Symbol`s are local to each `Document`'s `Interner`.
  - In Phase 3, lazy `document()` loading through `&self` will use an interior-mutable `DocumentStore` implementation (for example, fixed `OnceCell<Document>` slots) so secondary documents can be loaded on demand while keeping `#![forbid(unsafe_code)]`.
