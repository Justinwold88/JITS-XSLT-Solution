# ADR-0011: Step 2B — W3C XSLT 1.0 Conformance Push (88.49% to 95%+)

- **Status**: Accepted
- **Date**: 2026-12-15
- **Baseline**: `88.49%` (`1,683 / 1,902` passed, `219` failed on `main` @ `bd6c461`)

## Context

Phase 5 Step 2A (`PR #56`) established a clean W3C XSLT 1.0 baseline of `88.49%` (`+29` passes to `90.0%`, `+124` to `95.0%`). Inspection of live `failure_clusters` identified two high-leverage core clusters (`type/namespace` and `fn/key`) plus two remaining XSLT 2.0 / XPath 2.0 constructs (`<xsl:namespace>` and `instance of`) inside `type/namespace`.

## Decision

1. **Harness accuracy**: Filter unambiguous `<xsl:namespace\b` (XSLT 2.0) and `\binstance\s+of\b` (XPath 2.0) in `scripts/conformance.py` while keeping `attr/version` and `xsl:fallback` tests active.
2. **Human-authored core PR sequence** (all edits under `crates/jits-xslt-core/src/` are human-authored with failing-before/passing-after tests):
   - **PR 2B-1 (`type/namespace`)**: `eval.rs`, `result.rs`, `serialize.rs` — `xsl:element`/`xsl:attribute` explicit `namespace` prefix fixup and collision renaming (`namespace-3108`), empty default `xmlns=""` reset, `exclude-result-prefixes` retention for used prefixes, and `xsl:strip-space` `prefix:*` matching (`namespace-1601`).
   - **PR 2B-2 (`fn/key`)**: `eval.rs` (`KeyIndexCache`, `KeyFunction`, `KeyPatternResolver`), `pattern.rs` (`Anchor::Key`) — constant/numeric `use` expressions (`key-003`), node-set union deduplication in document order, lazy key index construction during `key(...)//step` pattern dispatch (`key-030`, `key-031`), and per-document scoping under `document()`.
   - **PR 2B-3 (`insn/number`)**: `numbering.rs` — `level="any"`/`multiple` `from`/`count` boundaries and non-positive/NaN formatting (`number-1102`, `number-1501`).
   - **PR 2B-4 (`decl/import` + `decl/strip-space` + `fn/id`)**: `compile.rs`, `eval.rs` — `xsl:import` ordering with comments/PIs, `strip-space` with `document()`, and `id()` token/node-set handling.

## Consequences

Completing PRs 2B-1 and 2B-2 clears the `90.0%` W3C XSLT 1.0 gate and positions the engine at `92%–95%+` with zero regressions to `#![forbid(unsafe_code)]`, MSRV `1.80.0`, or `libxslt` parity.
