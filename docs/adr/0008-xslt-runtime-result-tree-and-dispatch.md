# ADR-0008: XSLT 1.0 Runtime Execution, Result Tree Construction, and Serialization

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

With Step 3.1 (`ADR-0007`, PR #23) merged on `main`, `jits-xslt-core` compiles XSLT 1.0 stylesheets into an immutable `Stylesheet` IR (`TemplateRule`, `TemplateNode`, `CompiledAvtPart`, `CompiledExpression`, `Pattern`, `ExpandedQName`) and passes a 20-file corpus compile gate.

Step 3.2 introduces the runtime transformation engine (`Stylesheet::transform` and `Stylesheet::transform_to_bytes`). Five architectural choices must be locked down before writing the evaluator so that core instructions, Result Tree Fragments (RTFs), namespaces, security limits, and Phase 4 WASM DOM APIs compose cleanly:

1. **Result Tree vs. direct string streaming**: Should template execution stream serialized XML/HTML/text bytes directly, or build an in-memory result tree first and serialize it as a separate pass?
2. **Template dispatch & built-in rules**: How do `ranked_rules(mode)`, `xsl:apply-imports`, named templates, and W3C §5.8 built-in rules interact with `libxslt` conflict resolution?
3. **Evaluation context & RTF value boundary**: How are `current()`, lexical variables/parameters, RTFs, and XSLT-only functions wired into `jits-xslt-xpath` without coupling the XPath crate to XSLT?
4. **Compiled `xsl:output` profile & byte/string API**: How are `<xsl:output>` declarations merged across imports and exposed for both UTF-8 (`String`) and non-UTF-8 (`Vec<u8>`) encodings?
5. **Hardened execution & output budgets**: Where and how are `max_recursion_depth`, `max_output_bytes`, and `<xsl:message terminate="yes">` enforced?

## Decision

### 1. Result-Tree-First Execution with `ResultBuilder` + Separate Serialization (`result.rs` + `serialize.rs`)

Templates execute into a structured **Result Tree** backed by `jits-xslt-tree` (`Document` / `DocumentBuilder`), wrapped in a `ResultBuilder` that buffers pending start-tag attributes/namespaces and tracks XSLT-specific serialization metadata (such as `disable-output-escaping` on text nodes). Serialization (`serialize.rs`) runs as a distinct final pass over `(ResultTree, OutputProfile)`.

**Why `ResultBuilder` over raw `DocumentBuilder` or direct string streaming:**
- **Attribute placement and last-wins overrides (§7.1.3)**: `jits_xslt_tree::DocumentBuilder` rejects duplicate attributes by expanded name, whereas XSLT 1.0 requires later `xsl:attribute` writes on an open element to overwrite earlier ones (and ignores attributes emitted after a child node per `libxslt` recovery). Buffering pending start-tag attributes in an ordered map and flushing them right before the first child or `end_element()` preserves both invariants cleanly without changing `jits-xslt-tree`.
- **Result Tree Fragments (§11.1)**: `<xsl:variable>` and `<xsl:param>` bodies construct mini result trees (`RuntimeValue::ResultTreeFragment(Document)`), enabling uniform `xsl:copy-of` and string conversion without re-parsing serialized text.
- **Output method auto-detection (§16)**: When `<xsl:output method="..."/>` is omitted, XSLT 1.0 inspects the first result element (unnamespaced `html` ASCII case-insensitively with no preceding non-whitespace text selects `html`; otherwise `xml`).
- **Namespace fixup (§7.1.1, §7.1.2)**: Synthesizing missing `xmlns:*` declarations, applying `xsl:namespace-alias`, and omitting `exclude-result-prefixes` / `extension-element-prefixes` is exact on a tree.
- **Phase 4 WASM parity**: `XSLTProcessor.transformToDocument()` and `transformToFragment()` can project the result tree directly into browser DOM nodes without a serialize-then-parse round-trip.

**`disable-output-escaping` (§16.4):** Recorded per text `NodeId` on the result tree and honored only by XML/HTML serializers when writing element content. It is ignored inside attributes, comments, processing instructions, and Result Tree Fragments per spec.

### 2. Template Dispatch, Conflict Resolution (§5.5), `apply-imports` (§5.6), Named Calls (§6), and Built-In Rules (§5.8)

- **Dispatch order**: Template matching iterates `Stylesheet::ranked_rules(mode)`, which Step 3.1 pre-sorts by descending `(import_precedence, priority, source_order)`. The first rule whose `Pattern` matches the target `NodeRef` wins. This deterministically implements W3C §5.5 conflict resolution with `libxslt`-compatible last-wins tie-breaking (ADR-0004).
- **`xsl:call-template` (§6)**: Looks up templates by `rule.name == Some(target_qname)` (highest `import_precedence` wins, deduplicated across union branches of a rule that carries both `match` and `name`). Does not change focus (`node`, `position`, `size`).
- **`xsl:apply-imports` (§5.6)**: Restricts candidate rules in the current mode to those with `rule.import_precedence < active_rule.import_precedence`. If none match, falls through to the built-in rules.
- **Built-in template rules (§5.8)** when no stylesheet rule matches:
  - **Root / Element**: Recursively apply templates to all child nodes in the **same mode** with no parameters.
  - **Text / Attribute**: Copy the node's string value as a text node into the active result tree.
  - **Comment / Processing Instruction / Namespace**: No-op.

### 3. Execution Context, `RuntimeValue` RTF Boundary, and XSLT XPath Functions

A dedicated `TransformContext` owns:
- `DocumentStore` (`DocId(0)` = primary input document; subsequent `DocId`s = Result Tree Fragments and, in Step 3.4, `document()` inputs).
- `Focus` (`node: NodeRef`, `mode: Option<ExpandedQName>`, `position: usize`, `size: usize`, `current_rule`, `max_import_precedence`) plus `current_node: NodeRef` (updated on template invocation and `xsl:for-each`, distinct from XPath predicate context, backing `current()` per §12.4).
- Lexical variable/parameter scope stack keyed by `ExpandedQName` storing `enum RuntimeValue { XPath(jits_xslt_xpath::Value), ResultTreeFragment(Document) }`:
  - Keeping RTFs distinct from `Value::NodeSet` enforces W3C §11.1 (RTFs convert to strings and copy via `xsl:copy-of`, but are never exposed as ordinary XPath node-sets for `/`, `//`, or `[]`).
  - Local `xsl:param` declarations bind matching caller `xsl:with-param` values evaluated in the caller focus, falling back to default expressions/bodies when absent.
- XSLT-specific XPath functions (`current()`, `system-property()`, `function-available()`, `element-available()` in Step 3.2; `generate-id()`, `key()`, `document()`, `format-number()`, `unparsed-entity-uri()` staged across Steps 3.3–3.4) are exposed via `jits-xslt-xpath`'s `FunctionResolver` trait, keeping `jits-xslt-xpath` strictly pure XPath 1.0.

### 4. Compiled `OutputProfile` and `transform` / `transform_to_bytes` API (§16)

- `Stylesheet` retains a merged `OutputProfile` computed during compilation from all `<xsl:output>` declarations across imports (highest `import_precedence` wins for scalar attributes; `cdata-section-elements` are unioned as `ExpandedQName`s; defaults apply only after merging).
- Keep `Stylesheet::transform(&self, xml: &str) -> Result<String, XsltError>` as the UTF-8 convenience API, delegating to a new byte-oriented `Stylesheet::transform_to_bytes(&self, xml: &str) -> Result<Vec<u8>, XsltError>` so non-UTF-8 encodings (e.g., UTF-16) are represented accurately without corrupting Rust `String` invariants.

### 5. Forwards-Compatible Runtime Behavior (§2.5)

- `CompiledExpression::Deferred { source, error }` raises `XsltError::XPath` / `XsltError::Runtime` **only when executed**; unexecuted branches succeed cleanly.
- Unknown XSLT instructions carry their compiled `<xsl:fallback>` children from Step 3.1. When reached at runtime, all `<xsl:fallback>` blocks execute in source order; if none exist, execution returns `XsltError::Runtime`.

### 6. Hardened Limits & Runtime Error Taxonomy (ADR-0004)

- **Recursion depth (`EngineConfig::max_recursion_depth`, default 256)**: Checked before every nested `apply-templates`, `apply-imports`, `call-template`, and built-in rule frame entry. Exceeding the limit returns `XsltError::RecursionLimitExceeded(limit)` without stack overflow.
- **Output byte budget (`EngineConfig::max_output_bytes`, default 32 MiB)**: Enforced eagerly **both** incrementally in `ResultBuilder` during tree construction (preventing OOM from exponential templates before serialization starts) **and** on every checked write in `serialize_bytes`. Exceeding the limit returns `XsltError::OutputLimitExceeded(limit)`.
- **XPath budgets**: Every XPath expression and pattern predicate runs under `XPathLimits` derived from `EngineConfig`.
- **`XsltError` runtime variants**: Step 3.2 introduces structured runtime variants:
  - `XsltError::Runtime(String)`
  - `XsltError::Serialization(String)`
  - `XsltError::RecursionLimitExceeded(usize)`
  - `XsltError::OutputLimitExceeded(usize)`
  - `XsltError::Terminated(String)` (for `<xsl:message terminate="yes">`)

### 7. Serialization Methods (`serialize.rs`, §16)

Step 3.2 provides `xml`, `html`, and `text` serialization with bounded output accounting:
- **XML**: External parsed entity support (multiple root children allowed), XML declaration (`omit-xml-declaration`), `doctype-public`/`doctype-system`, `cdata-section-elements` (splitting `]]>`), namespace fixup, proper escaping, and `disable-output-escaping`.
- **HTML**: Case-insensitive no-namespace HTML 4.01 element rules, void elements (`br`, `hr`, `img`, `input`, `meta`, `link`, etc.), unescaped `<script>`/`<style>` content, boolean attribute minimization, and XML serialization for namespaced child subtrees (e.g., SVG).
- **Text**: Concatenates result-tree text nodes verbatim in document order with no markup or escaping.

## Consequences

- **Positive**: Clean separation between compile (`compile.rs`), result construction (`result.rs`), execution (`eval.rs`), and serialization (`serialize.rs`) keeps each module testable, `#![forbid(unsafe_code)]`, and ready for both CLI output and Phase 4 WASM DOM projection.
- **Positive**: Eager byte and recursion budgets protect against exponential XSLT bombs before serialization starts.
- **Positive**: `transform_to_bytes` cleanly decouples character encoding from Rust's UTF-8 `String` type.
- **Trade-off**: Tree-first execution uses more peak memory than streaming for very large outputs, which is bounded by `max_output_bytes` (default 32 MiB) and is required for spec-compliant RTFs, attribute last-wins, and output auto-detection.
- **Follow-on work**: Step 3.3 adds `xsl:sort`, `xsl:key` + `key()`, `xsl:number`, `xsl:decimal-format` + `format-number()`, `xsl:strip-space`/`xsl:preserve-space`, and `xsl:attribute-set`; Step 3.4 adds `document()` multi-doc loading, `generate-id()`, `unparsed-entity-uri()`, and full W3C XSLT 1.0 conformance + `libxslt` differential gating.
