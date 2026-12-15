# ADR-0008: XSLT 1.0 Runtime Execution, Result Tree Construction, and Serialization

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

With Step 3.1 (`ADR-0007`, PR #23) merged on `main`, `jits-xslt-core` compiles XSLT 1.0 stylesheets into an immutable `Stylesheet` IR (`TemplateRule`, `TemplateNode`, `CompiledAvtPart`, `CompiledExpression`, `Pattern`, `ExpandedQName`) and passes a 20-file corpus compile gate.

Step 3.2 introduces the runtime transformation engine (`Stylesheet::transform` and loader-aware execution). Five architectural choices must be locked down before writing the evaluator so that core instructions, Result Tree Fragments (RTFs), namespaces, security limits, and Phase 4 WASM DOM APIs compose cleanly:

1. **Result Tree vs. direct string streaming**: Should template execution stream serialized XML/HTML/text bytes directly, or build an in-memory result tree first and serialize it as a separate pass?
2. **Template dispatch & built-in rules**: How do `ranked_rules(mode)`, `xsl:apply-imports`, and W3C §5.8 built-in rules interact with `libxslt` conflict resolution?
3. **Evaluation context & XSLT XPath functions**: How are `current()`, lexical variables/parameters, RTFs, and XSLT-only functions wired into `jits-xslt-xpath` without coupling the XPath crate to XSLT?
4. **Forwards-compatible runtime execution**: How are `CompiledExpression::Deferred` and `<xsl:fallback>` evaluated?
5. **Hardened execution & output budgets**: Where and how are `max_recursion_depth`, `max_output_bytes`, and `<xsl:message terminate="yes">` enforced?

## Decision

### 1. Result-Tree-First Execution with Separate Serialization (`result.rs` + `serialize.rs`)

Templates execute into a structured **Result Tree** backed by `jits-xslt-tree` (`Document` / `DocumentBuilder`), paired with a small metadata side-table for XSLT-specific serialization flags (such as `disable-output-escaping` on text nodes). Serialization (`serialize.rs`) runs as a distinct final pass over `(ResultTree, OutputOptions)`.

**Why tree-first instead of direct string streaming:**
- **Attribute placement and last-wins overrides (§7.1.3)**: `xsl:attribute` can be emitted after an element opens (up until the first child node) and later attributes with the same expanded name overwrite earlier ones.
- **Result Tree Fragments (§11.1)**: `<xsl:variable>` and `<xsl:param>` bodies construct mini result trees that live in the same `DocumentStore` (`DocId`), enabling uniform `xsl:copy-of`, `string()`, and XPath evaluation without re-parsing serialized text.
- **Output method auto-detection (§16)**: When `<xsl:output method="..."/>` is omitted, XSLT 1.0 inspects the first result element (`html` case-insensitively in the null namespace selects `html`; otherwise `xml`).
- **Namespace fixup (§7.1.1, §7.1.2)**: Synthesizing missing `xmlns:*` declarations, applying `xsl:namespace-alias`, and omitting `exclude-result-prefixes` / `extension-element-prefixes` is exact on a tree.
- **Phase 4 WASM parity**: `XSLTProcessor.transformToDocument()` and `transformToFragment()` can project the result tree directly into browser DOM nodes without a serialize-then-parse round-trip.

**`disable-output-escaping` (§16.4):** Recorded per text `NodeId` on the result tree and honored only by XML/HTML serializers when writing element content. It is ignored inside attributes, comments, processing instructions, and Result Tree Fragments per spec.

### 2. Template Dispatch, Conflict Resolution (§5.5), `apply-imports` (§5.6), and Built-In Rules (§5.8)

- **Dispatch order**: Template matching iterates `Stylesheet::ranked_rules(mode)`, which Step 3.1 pre-sorts by descending `(import_precedence, priority, source_order)`. The first rule whose `Pattern` matches the target `NodeRef` wins. This deterministically implements W3C §5.5 conflict resolution with `libxslt`-compatible last-wins tie-breaking (ADR-0004).
- **`xsl:apply-imports`**: Restricts candidate rules in the current mode to those with `rule.import_precedence < active_rule.import_precedence`. If none match, falls through to the built-in rules.
- **Built-in template rules (§5.8)** when no stylesheet rule matches:
  - **Root / Element**: Recursively apply templates to all child nodes in the **same mode** with no parameters.
  - **Text / Attribute**: Copy the node's string value as a text node into the active result tree.
  - **Comment / Processing Instruction / Namespace**: No-op.

### 3. Execution Context, Lexical Scoping, and XSLT XPath Functions

A dedicated `TransformContext` owns:
- `DocumentStore` (`DocId(0)` = primary input document; subsequent `DocId`s = Result Tree Fragments and, in Step 3.4, `document()` inputs).
- `current_node: NodeRef` (updated on template invocation and `xsl:for-each`, distinct from the XPath context node inside predicates, backing `current()` per §12.4).
- Active template frame (`import_precedence`, `mode`) and current recursion depth.
- Lexical variable/parameter scope stack keyed by `ExpandedQName`:
  - Top-level `xsl:variable` / `xsl:param` declarations are evaluated lazily on first reference with explicit cycle detection (§11.4), and external top-level parameters may override `xsl:param` defaults.
  - Local `xsl:param` declarations bind matching caller `xsl:with-param` values by `ExpandedQName` or fall back to their default expression/body; shadowing rules follow §11.5 (local variables may shadow global variables, never another in-scope local variable).
- XSLT-specific XPath functions (`current()`, `system-property()`, `function-available()`, `element-available()` in Step 3.2; `generate-id()`, `key()`, `document()`, `format-number()`, `unparsed-entity-uri()` staged across Steps 3.3–3.4) are exposed via `jits-xslt-xpath`'s `FunctionResolver` trait, keeping `jits-xslt-xpath` strictly pure XPath 1.0.

### 4. Forwards-Compatible Runtime Behavior (§2.5)

- `CompiledExpression::Deferred { source, error }` raises `XsltError::XPath` / `XsltError::Runtime` **only when executed**; unexecuted branches (e.g., guarded by `element-available()` or `system-property('xsl:version')`) succeed cleanly.
- Unknown XSLT instructions carry their compiled `<xsl:fallback>` children from Step 3.1. When reached at runtime, all `<xsl:fallback>` blocks execute in source order; if none exist, execution returns `XsltError::Runtime`.

### 5. Hardened Limits & Runtime Error Taxonomy (ADR-0004)

- **Recursion depth (`EngineConfig::max_recursion_depth`, default 256)**: Checked on every `apply-templates`, `apply-imports`, `call-template`, and built-in rule frame entry. Exceeding the limit returns `XsltError::RecursionLimitExceeded(limit)` without stack overflow.
- **Output byte budget (`EngineConfig::max_output_bytes`, default 32 MiB)**: Tracked incrementally as result nodes and strings are appended **during execution** (not just at final serialization), preventing unbounded memory growth from exponential templates. Exceeding the limit returns `XsltError::OutputLimitExceeded(limit)`.
- **XPath budgets**: Every XPath expression and pattern predicate runs under `XPathLimits` derived from `EngineConfig`.
- **`XsltError` runtime variants**: Step 3.2 replaces `XsltError::NotImplemented` usage on the transform path with structured runtime variants:
  - `XsltError::Runtime(String)`
  - `XsltError::RecursionLimitExceeded(usize)`
  - `XsltError::OutputLimitExceeded(usize)`
  - `XsltError::Terminated(String)` (for `<xsl:message terminate="yes">`)

### 6. Serialization Methods (`serialize.rs`, §16)

Step 3.2 provides `xml`, `html`, and `text` serialization with bounded output accounting:
- **XML**: XML declaration (`omit-xml-declaration`), `doctype-public`/`doctype-system`, `cdata-section-elements`, namespace declarations, proper character escaping, and `disable-output-escaping`.
- **HTML**: HTML 4.01 void elements (`br`, `hr`, `img`, `input`, `meta`, `link`, etc.), unescaped `<script>`/`<style>` content, boolean attributes, and URI attribute percent-encoding.
- **Text**: Concatenates text nodes verbatim with no markup escaping.

## Consequences

- **Positive**: Clean separation between compile (`compile.rs`), execute (`eval.rs` / `result.rs`), and serialize (`serialize.rs`) keeps each module testable, `#![forbid(unsafe_code)]`, and ready for both CLI string output and WASM DOM projection.
- **Positive**: Output and recursion budgets are enforced eagerly before memory exhaustion can occur, preserving ADR-0004 security guarantees on hostile stylesheets.
- **Positive**: Step 3.2 unlocks end-to-end differential testing of real corpus stylesheets against `libxslt`.
- **Trade-off**: Tree-first execution uses more peak memory than streaming for very large outputs, which is bounded by `max_output_bytes` (default 32 MiB) and is required for spec-compliant RTFs, attribute last-wins, and output auto-detection.
- **Follow-on work**: Step 3.3 adds `xsl:sort`, `xsl:key` + `key()`, `xsl:number`, `xsl:decimal-format` + `format-number()`, and `xsl:strip-space`/`xsl:preserve-space`; Step 3.4 adds `document()` multi-doc loading, `generate-id()`, `unparsed-entity-uri()`, and full W3C XSLT 1.0 conformance + `libxslt` differential gating.
