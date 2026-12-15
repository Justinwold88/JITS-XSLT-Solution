# ADR-0009: Step 3.3 — Sorting, Keys, Numbering, Decimal Formatting, Source Whitespace, and Attribute Sets

- **Status**: Accepted
- **Date**: 2026-12-15
- **Supersedes**: None
- **Depends on**: [ADR-0004](0004-libxslt-error-parity-and-security.md), [ADR-0006](0006-multi-document-node-ref.md), [ADR-0007](0007-xslt-compiled-ir-and-patterns.md), [ADR-0008](0008-xslt-runtime-result-tree-and-dispatch.md)

## Context

Step 3.2 (ADR-0008, PRs #26–#35) delivered the core XSLT 1.0 execution engine, `ResultBuilder`, and XML/HTML/text serializers, reaching **59.33%** applicable W3C XSLT 1.0 conformance (`1,202 / 2,026`) with **16 / 20** real-world corpus stylesheets executing cleanly.

The remaining 4 corpus errors (`04-docbook-article.xsl`, `06-legal-statute.xsl`, `07-ubl-invoice.xsl`, `08-muenchian-grouping.xsl`) and the largest remaining clusters of W3C XSLT 1.0 test failures (`insn`, `decl`, `fn`) correspond to six well-bounded XSLT 1.0 features:

1. `xsl:sort` (§10)
2. `xsl:key` and `key()` (§12.2)
3. `xsl:number` (§7.7)
4. `xsl:decimal-format` and `format-number()` (§12.3)
5. Source-tree `xsl:strip-space` and `xsl:preserve-space` (§3.4)
6. `xsl:attribute-set` and `use-attribute-sets` (§7.1.4)

This ADR specifies the compile-time IR extensions on `Stylesheet` (`compile.rs`), the runtime architecture and module boundaries inside `jits-xslt-core`, and the security/resource-limit invariants (ADR-0004) for implementing all six features in six incremental milestones (M1–M6).

## Decision

### 1. Sorting (`xsl:sort`, §10) — Milestone M1

- **Where allowed**: Leading children of `xsl:apply-templates` and `xsl:for-each` (whitespace-only text is already stripped at compile time per §3.4).
- **Sort-spec evaluation**: Evaluate the AVT attributes `lang`, `data-type` (`text` | `number`), `order` (`ascending` | `descending`), and `case-order` (`upper-first` | `lower-first`) **once** in the outer context *before* evaluating per-node sort keys, per §10.
- **Key computation**: For each selected node in the input node-set, bind focus `(node, position, size)` to the unsorted node-set and evaluate each `xsl:sort/@select` (default `.`) to a string (`data-type="text"`) or IEEE 754 `f64` (`data-type="number"`).
- **Ordering & stability**:
  - Use Rust's stable `slice::sort_by` so ties preserve original document order.
  - For `data-type="number"`, order `NaN` before all finite numbers in `ascending` order and after all finite numbers in `descending` order (matching XSLT 1.0 §10 and `libxslt`).
  - For `data-type="text"`, compare Unicode scalar/case-folded keys honoring `case-order` (`upper-first` vs `lower-first`) with a deterministic tie-breaker; ASCII/Unicode case-folding is pure Rust with zero locale/C dependencies.
- **Post-sort focus**: `position()` and `last()` inside the loop or dispatched template reflect the **sorted** sequence; `current()` tracks the active sorted node.

### 2. Keys (`xsl:key` & `key()`, §12.2) — Milestone M2

- **Compiled IR (`Stylesheet.keys`)**:
  - Store `Vec<KeyDefinition>` where each entry holds `name: ExpandedQName`, `match_pattern: Pattern`, `use_expr: CompiledExpression`, and `namespaces: Arc<HashMap<String, String>>`.
  - Multiple `xsl:key` declarations sharing the same expanded `name` are **all retained** and unioned at lookup time (never overwritten by precedence).
  - Per §12.2, variable references (`$...`) inside `xsl:key/@match` or `xsl:key/@use` are rejected at compile time with `XsltError::Compile`.
- **Lazy per-document index (`eval.rs` / `keys.rs`)**:
  - Cache built indexes on `Evaluator` keyed by `(DocId, ExpandedQName)` -> `HashMap<String, Vec<NodeId>>` (nodes stored in document order, deduplicated).
  - Build the index lazily on the first `key(name, value)` call for a given `(doc_id, key_name)` by walking every node in `doc_id` (elements, attributes, text, comments, PIs, root) in document order, testing each matching `KeyDefinition.match_pattern`, evaluating `use_expr` with focus `(node, 1, 1)`:
    - If `use_expr` yields a `NodeSet`, index `node` under the string value of **each** node in that set.
    - Otherwise, index `node` under the string value of the scalar result.
  - Enforce the existing `EvalLimits` step/node budget while building indexes so hostile `match="//*"` keys cannot cause unbounded memory growth.
- **`key(qname, value)` XPath function**:
  - Resolves `qname` using the calling expression's in-scope namespace bindings.
  - Searches **only** the document containing the current context node (`context.node().doc`).
  - If `value` is a `NodeSet`, unions lookups for the string value of every node in `value`, returning a deduplicated `NodeSet` in document order.
  - Unlocks `corpus/08-muenchian-grouping.xsl`.

### 3. Numbering (`xsl:number`, §7.7) — Milestone M3

- **Dedicated module (`number.rs`)**: Isolates tree counting and format-token rendering from `eval.rs`.
- **Counting modes**:
  - If `value` is present: evaluate `value` as a number, round per XPath `round()` (half toward `+∞`), and format the single value (non-positive, `NaN`, or `Infinity` values convert via `Value::Number(v).to_string(...)` per §7.7.1).
  - Otherwise, count nodes in the source document using `level` (`single` default | `multiple` | `any`), optional `count` pattern (defaults to matching nodes with the same `NodeKind` and expanded name as the context node), and optional `from` pattern:
    - `single`: nearest ancestor-or-self matching `count` (stopped by `from`), plus 1 + count of preceding siblings matching `count`.
    - `multiple`: all ancestor-or-self nodes matching `count` after the nearest ancestor matching `from`, each numbered by 1 + preceding siblings matching `count`.
    - `any`: 1 + count of all preceding/ancestor-or-self nodes in document order matching `count` after the most recent node matching `from`.
- **Format string parser (§7.7.1)**:
  - Splits `format` AVT (default `"1"`) into optional leading prefix, alternating format tokens and separator tokens, and optional trailing suffix.
  - Supports `1` (and zero-padded `01`, `001`, ...), `a`, `A`, `i`, `I` (Roman numerals 1..3999, falling back to decimal outside range), plus `grouping-separator` and `grouping-size` AVTs and `letter-value` (`alphabetic` | `traditional`).
  - Unlocks `corpus/04-docbook-article.xsl` and `corpus/06-legal-statute.xsl`.

### 4. Decimal Formatting (`xsl:decimal-format` & `format-number()`, §12.3) — Milestone M4

- **Compiled IR (`Stylesheet.decimal_formats`)**:
  - `HashMap<Option<ExpandedQName>, DecimalFormat>` where `None` is the unnamed default format (`decimal-separator="."`, `grouping-separator=","`, `infinity="Infinity"`, `minus-sign="-"`, `NaN="NaN"`, `percent="%"`, `per-mille="‰"`, `zero-digit="0"`, `digit="#"`, `pattern-separator=";"`).
  - Merge declarations by `(name, import_precedence)`: higher precedence overrides lower; two declarations with the same `name` and **equal** precedence that specify different values for the same attribute produce a compile error (`XsltError::Compile`) per §12.3.
  - Validate single-character attributes (`decimal-separator`, `grouping-separator`, `minus-sign`, `percent`, `per-mille`, `zero-digit`, `digit`, `pattern-separator`) at compile time.
- **Dedicated module (`format_number.rs`)**:
  - Implements JDK 1.1 `DecimalFormat` semantics per XSLT 1.0 §12.3:
    - Positive and optional negative subpatterns separated by `pattern-separator`.
    - Prefix/suffix literals, `%` (`× 100`) and `‰` (`× 1000`) multipliers.
    - Integer minimum digits (`zero-digit`), fractional min/max digits (`zero-digit` / `digit`), grouping stride from the rightmost `grouping-separator` before the decimal point.
    - Half-to-even (bankers') rounding to match JDK 1.1 and `libxslt`, plus `-0.0`, `NaN`, and `±Infinity` handling.
  - `format-number(number, pattern, decimal_format_name?)` registered in `XsltFunctions` (`Arity::between(2, 3)`).
  - Unlocks `corpus/07-ubl-invoice.xsl`.

### 5. Source-Tree Whitespace Stripping (`xsl:strip-space` / `xsl:preserve-space`, §3.4) — Milestone M5

- **Compiled IR (`Stylesheet.whitespace_rules`)**:
  - Compile each whitespace-separated `NameTest` token (`*`, `prefix:*`, `local`, `prefix:local`) in `xsl:strip-space/@elements` and `xsl:preserve-space/@elements` into a `WhitespaceRule` with XSLT 1.0 §5.5 default priority (`*` -> `-0.5`, `prefix:*` -> `-0.25`, QName -> `0.0`), `import_precedence`, `document_order`, and `strip: bool`.
- **Pre-evaluation source tree filtering**:
  - When `Stylesheet.whitespace_rules` is non-empty, rebuild/filter the parsed source `Document` into a stripped `Document` before adding it to `DocumentStore` (keeping `jits-xslt-tree` immutable and zero-`unsafe`):
    - Preserve every non-whitespace text node.
    - Preserve any whitespace-only text node if an ancestor element carries `xml:space="preserve"` (nearest `xml:space` attribute wins).
    - Otherwise, resolve the highest-precedence, highest-priority, latest-document-order matching `WhitespaceRule` for the parent element's expanded name; drop the text node if `strip == true`.
  - Fast path: when `whitespace_rules.is_empty()`, skip filtering completely with zero overhead.

### 6. Attribute Sets (`xsl:attribute-set` & `use-attribute-sets`, §7.1.4) — Milestone M6

- **Compiled IR (`Stylesheet.attribute_sets`)**:
  - Store `HashMap<ExpandedQName, Vec<AttributeSetPart>>` sorted by `(import_precedence ascending, document_order ascending)` so higher-precedence / later definitions override earlier ones naturally via `ResultBuilder`'s last-wins attribute semantics.
  - Each `AttributeSetPart` retains its `use_attribute_sets: Vec<ExpandedQName>` and compiled `xsl:attribute` child instructions.
  - Detect circular `use-attribute-sets` chains at compile time (DFS cycle check -> `XsltError::Compile`).
- **Runtime expansion**:
  - Expand referenced attribute sets on:
    - Literal result elements (`xsl:use-attribute-sets`)
    - `xsl:element` (`use-attribute-sets`)
    - `xsl:copy` on `NodeKind::Element` (`use-attribute-sets`)
  - Attribute-set expansion runs immediately after `start_element` and **before** the element's explicit attributes / child instructions, ensuring explicit attributes always win per §7.1.4.

## Milestone Plan

| Milestone | Scope | Primary Files | Corpus Unlock |
| :--- | :--- | :--- | :--- |
| **M1** | `xsl:sort` | `eval.rs` | `08-muenchian-grouping` (partial) |
| **M2** | `xsl:key` + `key()` | `compile.rs`, `eval.rs`, `keys.rs` | `08-muenchian-grouping` |
| **M3** | `xsl:number` | `eval.rs`, `number.rs` | `04-docbook-article`, `06-legal-statute` |
| **M4** | `xsl:decimal-format` + `format-number()` | `compile.rs`, `eval.rs`, `format_number.rs` | `07-ubl-invoice` |
| **M5** | Source `xsl:strip-space` / `xsl:preserve-space` | `compile.rs`, `eval.rs` | W3C `decl` / `misc` |
| **M6** | `xsl:attribute-set` + `use-attribute-sets` | `compile.rs`, `eval.rs` | W3C `attr` / `decl` |

## Consequences

- **Positive**:
  - Unlocks all 4 remaining failing corpus stylesheets (`20 / 20` corpus stylesheets executing cleanly with exit `0`).
  - Covers the largest remaining W3C XSLT 1.0 failure buckets (`insn`, `decl`, `fn`, `attr`), positioning the engine cleanly toward Gate 3's ≥ 80% W3C conformance threshold.
  - Keeps `jits-xslt-tree` immutable and `#![forbid(unsafe_code)]`, with zero C/locale dependencies and full `wasm32-unknown-unknown` compatibility.
- **Trade-offs**:
  - Source-tree whitespace stripping constructs a filtered `Document` copy only when `xsl:strip-space` is declared; this is linear in document size and bounded by existing parser/node limits.
  - Pure-Rust text sorting uses Unicode/ASCII case-folding rather than ICU/OS collation tables, keeping the WASM bundle small and deterministic across platforms.
