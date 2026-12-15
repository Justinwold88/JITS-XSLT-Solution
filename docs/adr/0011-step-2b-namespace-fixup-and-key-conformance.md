# ADR-0011: Step 2B — W3C XSLT 1.0 Conformance Push (88.49% to 95%+)

- **Status**: Accepted. Exit target decided 2026-12-15: 95%, reached through Steps 2B and 2C; see Exit Target below.
- **Date**: 2026-12-15
- **Baseline as first recorded**: `88.49%` (`1,683 / 1,902` passed, `219` failed) on `main` @ `bd6c461`
- **Baseline after PR #58's harness filter**: `88.57%` (`1,674 / 1,890` passed, `216` failed) on `main` @ `2db0779` (Conformance Dashboard run of 2026-12-15, reproduced locally against `w3c/xslt30-test @ fddf1cf`)
- **Supersedes / Extends**: ADR-0004, ADR-0009, ADR-0010

## Context

Phase 5 Step 2A cleaned up the W3C XSLT 1.0 harness so the pass rate measures the engine rather than the test filter:

- **PR #52** added `failure_clusters` (per-test-set and per-reason) to `conformance.json`.
- **PR #55** skipped stylesheets declaring `version >= 2.0`; **PR #56** replaced that header check, which had skipped 1,984 migrated XSLT 1.0 tests, with four unambiguous XSLT 2.0+ syntax checks (`N to M`, `as=`, `mode="#..."`, `*:name`).
- **PR #58** (this ADR's first version) added two more syntax filters, `<xsl:namespace\b` and `\binstance\s+of\b`. They removed 12 applicable tests (9 passing, 3 failing), which moved the baseline from `88.49%` to `88.57%`.

### Gate arithmetic (post-#58 denominator: 1,890)

| Target | Passes needed | Gap from 1,674 |
| :--- | :--- | :--- |
| **90.0%** | `1,701` | **+27** |
| **95.0%** | `1,796` | **+122** |

### Target clusters (live `failure_clusters` @ `2db0779`)

| Test set | Failing | Dominant failure |
| :--- | :---: | :--- |
| `type/namespace` | **59** | 38 output mismatches; 17 `unbound namespace prefix ... in QName` runtime errors |
| `fn/key` | **20** | 8 output mismatches; 5 `key() arguments must be string literals`; 2 `variable references are not allowed in xsl:key use expressions` |
| `insn/number` | **13** | 5 output mismatches; 3 `variable ... is not defined`; 2 `unknown function current()` |
| `decl/import` + `decl/include` | **7** | 6 `xsl:import must precede every other top-level element` |
| `decl/strip-space` | **5** | 2 `expression before '/' must be a node-set` |
| `fn/id` | **6** | 3 output mismatches; 2 DTD policy errors |
| **Total** | **110** | |

### Applicability finding

185 of the 216 remaining failures run stylesheets that declare `version="2.0"` or `"3.0"`, even though the W3C catalog tags them `XSLT10+`. An XSLT 1.0 processor runs those in forwards-compatible mode, and some of their expected results encode XSLT 2.0 semantics. Examples confirmed by reading the stylesheets:

- `key-003` expects `Intro Section SS Section Exp Section Num Section,…`, which is XSLT 2.0 `xsl:value-of` joining a sequence with spaces. The engine prints `Intro Section,Intro Section,,`, the string-value of the first node, which is correct XSLT 1.0 (§7.6.1).
- `key-032`–`key-035`, `key-065` put a variable reference inside `key()` in a pattern. XSLT 1.0's `KeyPattern` takes two `Literal`s (§5.2), so the current compile error is correct.
- `key-037`, `key-062` reference variables in `xsl:key/@use`, an error in XSLT 1.0 (§12.2); `compile.rs` already rejects it.
- `key-036` (`xsl:for-each-group`), `key-077` (two-argument `id()`), `key-044` (XPath 2.0 expression syntax) and `strip-space-025` (`Q{}` EQName) are XSLT/XPath 2.0+ constructs.
- `number-1701`, `number-1702` call `current()` in an `xsl:number` count pattern; XSLT 1.0 forbids `current()` in patterns (§12.4).
- `id-031` references a variable in an `xsl:template` match pattern, an error in XSLT 1.0 (§5.3).

## Decision

1. **Harness accuracy (PR #58)**: filter unambiguous `<xsl:namespace\b` (XSLT 2.0) and `\binstance\s+of\b` (XPath 2.0) in `scripts/conformance.py` while keeping `attr/version` and `xsl:fallback` tests active.
2. **Guardrail (follows from ADR-0004's `libxslt` parity)**: a failing W3C test is fixed only when its expected result is also correct XSLT 1.0 behavior. Tests whose expected output depends on XSLT 2.0 semantics stay failing rather than bending 1.0 semantics, and each PR description lists which target tests it leaves alone and why.
3. **Human-authored core PR sequence**. All edits under `crates/jits-xslt-core/src/` are human-authored, with failing-before/passing-after tests:

### PR 2B-1 — `type/namespace` (59 failing)

- **Files**: `eval.rs`, `result.rs`, `serialize.rs`.
- **Root cause found in the code**: `construct_name` (`eval.rs`) calls `resolve_qname` before it looks at the `namespace` attribute, so `<xsl:element name="az:foo" namespace="http://barz.com/">` fails with `unbound namespace prefix` whenever `az` is not declared. XSLT 1.0 §7.1.2 only requires the prefix to be bound when `namespace` is absent. This accounts for 17 failures (`namespace-3108`, `3118`, `3119`, `3128`, `3130`, `3131`, `3134`, `3137`, `3143`, `3148`, `3149`, `3151`, `3153`, `3304`, `3310`, `3311`, `3313`).
- **Second cause**: `ExpandedQName` carries no prefix, so `ResultBuilder::fixup_name` (`result.rs`) picks a prefix from in-scope bindings or generates `ns0…`, dropping the prefix the stylesheet named.
- **Change**:
  - When `namespace` is present, check the QName only lexically, take its local part, and keep the lexical prefix as a hint.
  - Pass the hint to `fixup_name`; reuse it unless it is already bound to a different URI in scope, in which case rename (generated prefix). Apply the same path to `xsl:attribute`, which never takes the default namespace.
  - Empty default `xmlns=""` reset and `exclude-result-prefixes` retention for used prefixes, confirmed test by test during triage.
- **Note**: `xsl:strip-space` `prefix:*` matching already exists (`SpaceNameTest::Namespace` in `should_strip_element`). `namespace-1601` fails on output prefixes, not on stripping, so it is triaged with the prefix-hint work.

### PR 2B-2 — `fn/key` (20 failing)

- **Files**: `eval.rs` (`KeyIndexCache`, `KeyFunction`), `pattern.rs` (`Anchor::Key`, `KeyPatternResolver`).
- **Root cause found in the code**: `pattern.rs` parses `key('k','v')//step` into `Anchor::Key` and asks a `KeyPatternResolver` whether a node is in the key, but nothing in the crate implements `KeyPatternResolver`. Every runtime caller (template dispatch, `pattern_matches`, `count_matches`, `xsl:number` `from`, `xsl:key` `match`) calls `Pattern::matches`, which passes `None`, so a `key()`-anchored pattern never matches. `key-030` produces `<out/>` instead of eight `Found target p` lines.
- **Change**:
  - Implement `KeyPatternResolver` over the existing `KeyIndexCache`, moving the lazy index build out of `KeyFunction::call` into a shared helper so both paths build each `(DocId, key name)` index once.
  - Call `matches_with_keys` at the runtime call sites. The existing `building` set keeps guarding against recursive key definitions.
  - Per-document scoping under `document()` already holds, because the cache is keyed by `DocId`; union deduplication in document order is confirmed with tests.
- **Left alone under the guardrail**: `key-003`, `key-032`–`key-037`, `key-044`, `key-062`, `key-065`, `key-077` (11 tests; see Context).

### PR 2B-3 — `insn/number` (13 failing)

- **Files**: `eval.rs` (`numbering_sequence`, `count_matches`), `pattern.rs`, `numbering.rs`.
- **Correction to the first version**: the `level="single" | "multiple" | "any"` walk and its `from`/`count` boundaries live in `eval.rs` `numbering_sequence`. `numbering.rs` only formats (`format_numbers`, `format_one`), so non-positive and NaN formatting changes go there.
- **Root cause found in the code**: `Pattern::matches` evaluates predicates with namespaces only, so a local variable used in a count pattern fails with `variable $n is not defined` (`number-1601`, `number-1902`, `number-1903`). Unlike `xsl:template/@match` and `xsl:key`, XSLT 1.0 does not forbid variable references in `xsl:number` patterns, so the pattern context needs the in-scope variable bindings.
- **Triage**: the output mismatches in `number-1501`, `number-1502`, `number-1801`, `number-3229` and `number-4001`.
- **Not engine work**: `number-1102` fails because the harness cannot evaluate its `<assert>`; `number-4501` needs an external DTD, which stays forbidden (ADR-0004); `number-1701`/`1702` are left alone under the guardrail.

### PR 2B-4 — `decl/import` + `decl/include` + `decl/strip-space` + `fn/id` (18 failing)

- **Files**: `compile.rs`, `eval.rs`.
- **Root cause found in the code**: `expand_includes` passes the including module's `seen_non_import` flag into the included module, so an included stylesheet's own leading `xsl:import` is rejected once the includer has a template before the `xsl:include`. XSLT 1.0 §2.6.2 moves those imports up after the includer's imports; the collected `imports` list already does that, so only the check is wrong. `validate_import_order` already checks each module on its own. This covers `import-0501`, `import-0502a`, `import-0901`, `import-0902a`, `include-0701` and `include-0702a`, plus `import-0701` to triage.
- **`strip-space`**: `strip-space-001` and `strip-space-024` fail with `the expression before '/' must be a node-set, found a string`; triage against `document()` handling. `strip-space-005` is a harness `<assert>` gap and `strip-space-025` is a `Q{}` EQName.
- **`id()`**: triage `id-003`, `id-016` and `id-036`. `id-014` needs parameter entities (outside the ADR-0002 DTD subset), `id-035` needs an external DTD (ADR-0004), and `id-031` is left alone under the guardrail.

## Milestone Plan

| PR | Scope | Primary Files | Failing in cluster | Engine-fixable after triage (upper bound) |
| :--- | :--- | :--- | :---: | :--- |
| **2B-1** | Namespace prefix fixup | `eval.rs`, `result.rs`, `serialize.rs` | 59 | `≤ 58` (`namespace-3202` is a harness assert error) |
| **2B-2** | `key()` patterns | `eval.rs`, `pattern.rs` | 20 | `≤ 9` |
| **2B-3** | `xsl:number` | `eval.rs`, `pattern.rs`, `numbering.rs` | 13 | `≤ 9` |
| **2B-4** | Import/include, strip-space, `id()` | `compile.rs`, `eval.rs` | 18 | `≤ 13` |
| **Total** | | | **110** | **`≤ 89`** |

## Code Walkthrough

The four places in the current code that the sequence changes:

```rust
// eval.rs: the prefix is resolved before `namespace` is considered (PR 2B-1)
fn construct_name(value: &str, namespace: Option<&str>, namespaces: &HashMap<String, String>, ...) {
    let resolved = resolve_qname(value, namespaces, description)?; // errors on an unbound prefix
    if let Some(namespace) = namespace { ... }
}

// pattern.rs: key() anchors need a resolver, but runtime callers pass none (PR 2B-2)
pub fn matches(&self, doc: &Document, node: NodeId) -> Result<bool, XPathError> {
    self.matches_with_keys(doc, node, None)
}
// eval.rs, template dispatch
if pattern.matches(document, node.node)? { ... }

// eval.rs: one lazily built index per (document, key name); PR 2B-2 reuses it
struct KeyIndexCache {
    indexes: HashMap<(DocId, ExpandedQName), HashMap<String, Vec<NodeId>>>,
    building: HashSet<(DocId, ExpandedQName)>,
}

// compile.rs: the includer's flag leaks into the included module (PR 2B-4)
self.expand_includes(Arc::clone(&included), included_root, ..., seen_non_import, included_module)
```

## Key Features

- **Namespace-correct construction**: `xsl:element` and `xsl:attribute` with an explicit `namespace` work without a declared prefix, keep the stylesheet's prefix where it is safe, and rename only on a real collision.
- **`key()` in patterns**: `match="key('k','v')//p"` and `key()` in `xsl:number`/`xsl:key` patterns use the same bounded, lazily built per-document index as the `key()` function.
- **Variables in `xsl:number` patterns**: `count` and `from` see the in-scope variables, as XSLT 1.0 allows.
- **Include/import precedence**: imports inside included modules are accepted and placed after the includer's imports (§2.6.2).
- **Honest measurement**: each PR states which target tests it fixes, which it leaves alone under the guardrail, and why.
- **Unchanged guarantees**: `#![forbid(unsafe_code)]`, MSRV `1.80.0`, secure-by-default DTD and resource limits (ADR-0004), and `20 / 20` `libxslt` differential parity.

## Consequences

- **90% gate**: `+27` passes are needed. PR 2B-1 alone has up to 58 engine-fixable failures, so completing 2B-1 and 2B-2 clears the `90.0%` gate.
- **Ceiling**: completing all four PRs fixes at most 89 tests, which gives `1,763 / 1,890` (`93.28%`). Even fixing all 110 target failures would give `1,784 / 1,890` (`94.39%`). **95% is not reachable with Step 2B alone on the current denominator**, so Step 2C closes the gap; see Exit Target.
- **Security**: no change to the external DTD, external entity or `allow_external_resources` defaults. The DTD-policy failures stay failing by design.
- **Parity**: the guardrail keeps `xsltproc` differential parity at `20 / 20` and keeps XSLT 2.0 behavior out of the 1.0 engine.
- **Authorship**: all core engine changes (`jits-xslt-core`) remain human-authored by Justin for NLnet / NGI Zero eligibility.

## Exit Target: 95% via Step 2C

Decided 2026-12-15 by Justin: **keep 95% as the target and add a Step 2C**. The other two options (a 90% Step 2B exit gate with a retitle, and a reviewed per-test exclusion list for expected results that depend on XSLT 2.0 semantics) were not taken. The denominator stays `1,890`.

- **Step 2B scope is unchanged**: PRs 2B-1 to 2B-4 as above, with the guardrail. Their ceiling is `1,763 / 1,890` (`93.28%`).
- **What Step 2C must add**: 95% needs `1,796` passes. Measured from the 2B ceiling, Step 2C must add at least **33** passes; every 2B test that triage leaves unfixed adds one more to that number.
- **Step 2C candidates** (next largest clusters after this ADR's targets): `misc/whitespace` (12), `misc/xml-version` (9), `expr/data-manipulation` (7), `insn/copy` (7) and `misc/bug` (7). Several of these also involve XSLT 2.0 syntax or the DTD policy, so the guardrail and ADR-0004 still apply there.
- **Step 2C gets its own ADR**, with its own triage and baseline taken after Step 2B lands. This ADR does not fix its scope or PR sequence.

## Validation

```bash
cargo build --release -p jits-xslt-cli
git clone --depth 1 https://github.com/w3c/xslt30-test.git conformance-suite/w3c-xslt
python3 scripts/conformance.py --suite-dir conformance-suite/w3c-xslt \
  --engine target/release/jits-xslt --out dashboard/dist/conformance.json
```
