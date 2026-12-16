# ADR-0012: Step 2C — Closing the Gap to 95.0%+ W3C XSLT 1.0 Conformance

- **Status**: Proposed
- **Date**: 2026-12-15
- **Baseline**: `93.35%` (`1,755 / 1,880` passed, `125` failed, `12,721` skipped) on `main` @ `603607b` (Conformance Dashboard run of `2026-12-16T02:11:59Z`)
- **Supersedes / Extends**: ADR-0011 (Step 2B)

## Context

Step 2B (**PR #64**, `1ecd518`) landed all four core conformance patches (`2B-1` namespace prefix fixup, `2B-2` `key()` in match patterns, `2B-3` `xsl:number` fixes, `2B-4` imports/includes and whitespace) with 32 new tests, moving live W3C XSLT 1.0 conformance from **88.57%** (`1,674 / 1,890`) to **92.91%** (`1,756 / 1,890`, **+82 passes**, zero regressions, `20/20` `libxslt` differential parity intact).

**PR #65** (`603607b`) added `<on-multiple-match value="error"/>` filtering to `scripts/conformance.py` (since `jits-xslt` implements XSLT 1.0 §5.5 recovery mode), moving the live baseline to **93.35%** (`1,755 / 1,880`, **125 failed**).

### Gate arithmetic (post-#65 denominator: 1,880)

| Target | Passes needed (on 1,880) | Gap from 1,755 |
| :--- | :---: | :---: |
| **95.0%** | `1,786` | **+31** |
| **96.0%** | `1,805` | **+50** |

### Full breakdown of the 125 remaining failures (`main` @ `603607b`)

#### 1. Unambiguous XPath 2.0 / XSLT 2.0 syntax leaks in `scripts/conformance.py` (~29 failures)

These W3C catalog tests are tagged `XSLT10+` but use syntax that does not exist in XPath 1.0 or XSLT 1.0:

| Leak | Failing tests (est.) | Evidence in `conformance.json` |
| :--- | :---: | :--- |
| XPath 2.0 `DoubleLiteral` scientific notation (`...e0` / `E0`) | **21** | `type/boolean` (7), `type/string` (6), `expr/math` (4: `math-2506`–`2509`), `fn/format-number` (4: `013`, `034`, `036`, `037`) — XPath 1.0 §3.7 `Number` has no exponent |
| XPath 2.0+ functions (`doc()`, `doc-available()`) | **3** | `document-1003`, `document-1004`, `predicate-055` |
| XPath 2.0 value comparisons (`eq`, `ne`, `lt`, `le`, `gt`, `ge`) | **2+** | `predicate-053` (`lt`), `insn/attribute` (`eq`) |
| EQName `Q{...}local`, multi-mode `mode="a b c"`, `element()` kind test, `/(...)` step | **4** | `strip-space-025`, `initial-mode-005`, `type-0138`, `expression-0906` |

#### 2. Harness assertion gaps in `scripts/conformance.py` (9 failures)

| Gap | Count | Sample tests |
| :--- | :---: | :--- |
| `unsupported assertion: assert-message` | **4** | `version-001`, `version-017`, `message-0202`, `misc/bug` |
| `unsupported assert xpath: Invalid expression` (XPath 2.0 `<assert>` rejected by `lxml`) | **5** | `strip-space-005`, `position-1602`, `sort-002`, etc. |

#### 3. Real XSLT 1.0 engine targets for Step 2C (~35–42 failures)

| Test set | Failing | Dominant failure / focus |
| :--- | :---: | :--- |
| `misc/whitespace` + `attr/version` | **~7–10** | `xsl:fallback` not implemented & unknown XSLT instruction fallback in forwards-compatible mode (§2.5, §15) |
| `expr/data-manipulation` | **7** | `data-manipulation-020`–`026` (`output mismatch`) |
| `misc/xml-version` | **7** | `xml-version-002`, `007`–`010` (`serialization regex mismatch`) |
| `decl/attribute-set` | **4** | `attribute-set-1508`, `1509`, `1802`, `1814` (`output mismatch`) |
| `decl/variable` | **3** | `variable-1501`, `2304`, `2701` (`output mismatch`) |
| `insn/attribute` + `insn/construct-node` | **4–5** | Namespace-axis assertions (`/root/namespace::ped=...`), `construct-node-007`, `022` |
| `misc/bug` + singletons (`math-1507`, `predicate-020`, `select-6101`, `namespace-1601`) | **~6–8** | Real XSLT 1.0 edge cases (excluding `/tmp/bug42.xml` / `/tmp/xbug45a.xml` external-file tests) |

#### 4. Intentional guardrails (stay failing by design, ~35–40 failures)

Per **ADR-0002**, **ADR-0004**, and **ADR-0011**, `jits-xslt` will **not** weaken security defaults or bend XSLT 1.0 semantics for XSLT 2.0 expected outputs:

- **XSLT 2.0 semantics**: `fn/key` (~11–13: non-literal `key()` pattern args, variables in `xsl:key/@use`, 2.0 `xsl:value-of` sequence joining), `number-1701`/`1702` (`current()` in pattern), `id-031` (variable in match pattern), `strip-space-001`/`024` & `type/namespace` (atomic step before `/`).
- **Secure-by-default XML/DTD policy**: external DTDs (`htmllat1.dtd`, `id164.dtd`), external entities (`extEnt` in `insn/copy`), and parameter entities (`misc/docbook`, `id-014`).

## Decision

Reach and exceed **95.0%** W3C XSLT 1.0 conformance cleanly in **four scoped PRs**, enforcing the ADR-0011 XSLT 1.0 guardrail (fix a test only when its expected result is valid XSLT 1.0) and strict human authorship on `crates/jits-xslt-core` and `crates/jits-xslt-tree`:

### PR 2C-0 — Harness accuracy & `assert-message` support (`scripts/conformance.py`)
1. Support `<assert-message>` by capturing `stderr` from `jits-xslt` (`xsl:message` output) and evaluating the catalog's message assertion against it (**+4 real passes**).
2. Add transparent, logged skips for unambiguous XPath 2.0+ constructs that cannot occur in XPath 1.0: `DoubleLiteral` scientific notation (`[0-9]e[+-]?[0-9]`), `doc()` / `doc-available()`, EQNames (`Q{...}`), and XPath 2.0 `<assert>` expressions that `lxml` cannot evaluate. Keep every skip visible in `skip_reasons` in `conformance.json`.

### PR 2C-1 — `xsl:fallback` & forwards-compatible processing (Core, human-authored)
- Implement XSLT 1.0 §2.5 / §15 `xsl:fallback`: when an unknown XSLT instruction is executed in forwards-compatible mode (`version > 1.0`), execute its `xsl:fallback` child instructions instead of failing with `instruction xsl:fallback is not implemented`.
- **Target gain**: **+6 to +10 passes** across `attr/version` and `misc/whitespace` with unit tests in `crates/jits-xslt-core/tests/runtime_step2c_fallback.rs`.

### PR 2C-2 — Data manipulation, attribute sets, variables & constructed nodes (Core, human-authored)
- Triage and fix valid XSLT 1.0 `output mismatch` bugs in `expr/data-manipulation` (`020`–`026`), `decl/attribute-set` (`1508`, `1509`, `1802`, `1814`), `decl/variable` (`1501`, `2304`, `2701`), `insn/construct-node` (`007`, `022`), and `insn/attribute` namespace-axis cases.
- **Target gain**: **+12 to +18 passes** with unit tests in `crates/jits-xslt-core/tests/runtime_step2c_runtime.rs`.

### PR 2C-3 — XML serialization & remaining 1.0 edge cases (Core, human-authored)
- Triage and fix valid XSLT 1.0 cases in `misc/xml-version` (`xsl:output` version/declaration serialization), `math-1507`, `predicate-020`, `select-6101`, `namespace-1601`, and valid `misc/bug` cases.
- **Target gain**: **+8 to +12 passes** with unit tests in `crates/jits-xslt-core/tests/runtime_step2c_serialization.rs`.

## Exit Criteria

- Live W3C XSLT 1.0 conformance **≥ 95.0%** on the `Conformance Dashboard` (and **≥ 95.0%** even when measured against the pre-2C `1,880` denominator once PRs 2C-1 through 2C-3 land).
- **100.0% (`20/20`)** `libxslt` differential parity preserved.
- Zero regressions in workspace tests, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `scripts/check_safety.py` (`#![forbid(unsafe_code)]`), WASM, Python, and C API CI jobs.
- After Step 2C meets the 95.0% exit gate, Phase 5 moves to **OSS-Fuzz onboarding**, release packaging (`crates.io`, PyPI, npm, Chrome/Edge store), and **`v1.0.0`**.
