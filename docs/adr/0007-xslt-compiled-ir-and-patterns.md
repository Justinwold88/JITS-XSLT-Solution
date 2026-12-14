# ADR-0007: Compiled XSLT 1.0 Stylesheet IR and Bottom-Up Pattern Matching

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

In Phase 3, `jits-xslt-core` compiles XSLT 1.0 stylesheets (`<xsl:stylesheet>`, `<xsl:transform>`, and literal-result-element stylesheets) and executes them against XML documents parsed by `jits-xslt-tree`.

Two architectural choices shape both correctness and performance before writing the engine:

1. **Interpreting the raw stylesheet `Document` vs. compiling to an immutable IR**: Walking the raw XML tree during transformation requires re-parsing XPath expressions, Attribute Value Templates (`{expr}`), QNames, and namespace scopes on every template invocation, and defers static XSLT 1.0 errors until runtime.
2. **Evaluating `match` patterns top-down vs. bottom-up**: W3C XSLT 1.0 §5.2 defines a `match` pattern as a node matches if it is in the result of evaluating the pattern as an expression from *some* ancestor. Evaluating patterns top-down from every ancestor is prohibitively slow ($O(N^2)$) and complicates conflict resolution.

## Decision

1. **Immutable Compiled Stylesheet IR (`Stylesheet`)**:
   - `Stylesheet::compile` and `Stylesheet::compile_with_loader` parse the stylesheet XML via `XmlRsParser` (subject to `ParserLimits`) and lower it once into an immutable, owned Rust IR (`Stylesheet`).
   - Every XPath expression (`select`, `test`, `use`, `count`, `from`, `value`) is pre-parsed into `jits_xslt_xpath::CompiledExpr`; every Attribute Value Template is pre-parsed into `Avt` parts (`Literal` / `CompiledExpr`); every instruction captures its static in-scope `Namespaces` map.
   - `Stylesheet` is `Send + Sync`, allowing compile-once / transform-many execution across CLI runs, WASM workers, and future Python/C bindings.
   - Static XSLT 1.0 errors (invalid XPath, malformed patterns or AVTs, missing required attributes, unknown XSLT elements in the XSLT 1.0 namespace, import cycles, or disallowed external resources) are rejected eagerly at compile time.
2. **Import Precedence & `ResourceLoader` Enforcement**:
   - `xsl:import` and `xsl:include` resolve URIs synchronously through `ResourceLoader` (ADR-0005), guarded by `EngineConfig::allow_external_resources` (ADR-0004) and tracked in an active-URI stack to reject import/include cycles.
   - Each stylesheet module receives a monotonically increasing `import_precedence` (imported modules strictly lower than the importing module; `xsl:include` shares the includer's precedence).
3. **Bottom-Up Pattern Compiler & Matcher (`pattern.rs`)**:
   - XSLT 1.0 `match` patterns are parsed directly according to the W3C §5.2 pattern grammar (`|` union of location-path patterns, `/` and `//` separators, `child::` / `attribute::` step axes, `id()` / `key()` root anchors, and XPath predicates via `jits_xslt_xpath::parse`).
   - Union patterns (`a | b/c`) are split at compile time into independent `TemplateRule` entries so each branch computes its own W3C §5.5 default priority (`0.0` for `QName`/`@QName`/`processing-instruction('x')`, `-0.25` for `prefix:*`/`@prefix:*`, `-0.5` for `*`/`@*`/`node()`/`text()`/`comment()`/`processing-instruction()`, and `0.5` for multi-step paths, predicates, `id()`, `key()`, or `/`), unless overridden by an explicit `priority` attribute.
   - Matching runs right-to-left (bottom-up) from the candidate `NodeRef`: the rightmost step's node kind and QName test reject non-matching nodes in $O(1)$ before walking `parent` (`/`) or `ancestors` (`//`) or evaluating predicates.
4. **Deterministic Conflict Resolution**:
   - Template rules per `mode` are pre-sorted at compile time in descending order of `(import_precedence, priority, doc_order)`.
   - Dispatch picks the first matching rule, naturally selecting highest import precedence, highest priority, and—as the XSLT 1.0 §5.5 recovery tie-breaker matching `libxslt` (ADR-0004)—the last matching template in document order.
5. **Result Tree Fragments via `DocumentPool` (ADR-0006)**:
   - Result Tree Fragments (`xsl:variable` / `xsl:param` with template body) materialize as `Document` instances inside the transform's `DocumentStore` / `DocumentPool`, reusing `NodeRef` without a separate tree representation.

## Consequences

- **Positive**:
  - Zero `unsafe` code and zero new external crate dependencies (`jits-xslt-core` depends only on `jits-xslt-tree` and `jits-xslt-xpath`).
  - Fast $O(1)$ rejection on template dispatch and zero repeated XPath/AVT parsing during transformation.
  - Clean separation between compile-time validation (Step 3.1) and runtime execution/serialization (Steps 3.2–3.6).
- **Trade-offs**:
  - Each instruction carries or references its static `Namespaces` scope, slightly increasing compiled `Stylesheet` memory footprint in exchange for zero runtime namespace-axis lookups on the stylesheet tree.
  - Pattern predicates using `position()` or `last()` must compute proximity position against the parent's matching sibling/attribute sequence (W3C §5.2) during bottom-up matching.
