# XPath 1.0 conformance suite

The Gate 2 conformance suite for `jits-xslt-xpath`: about 700 cases, each one
expression with the result the
[XPath 1.0 Recommendation](https://www.w3.org/TR/1999/REC-xpath-19991116/)
gives for it, grouped by the part of the specification that defines that
result. The cases and documents were written for this repository and are
licensed like it (MIT OR Apache-2.0). No third-party test material is copied
in.

The runner is the `xpath-conformance` binary of
`crates/jits-xslt-conformance`. CI runs it on every pull request and every
push to `main`, and fails when fewer than 90% of the cases pass, overall or
in any one section.

## Layout

| Path | What it holds |
| :--- | :--- |
| `suite.json` | The suite's name, the case format version (1) and the section files, in report order |
| `cases/2-location-paths.json` | §2: location steps, the 13 axes, node tests, predicates, abbreviations |
| `cases/3-expressions.json` | §3: variables, function calls, unions, booleans, the comparison matrix, arithmetic, literals, lexical rules |
| `cases/4-functions.json` | §4: all 27 core functions, including wrong argument counts and types |
| `cases/5-data-model.json` | §5: the seven node types, document order, and node-sets that span documents |
| `cases/errors-and-limits.json` | Syntax errors, unknown names, type errors and the jits-xslt evaluation and parsing limits |
| `documents/*.xml` | The documents the cases run against |
| `known_libxml2_divergences.json` | Every case where libxml2 gives another result, with the rule of the Recommendation it breaks |

## Running it

```bash
cargo run -p jits-xslt-conformance -- --out target/conformance/xpath-conformance.json
```

| Option | Meaning |
| :--- | :--- |
| `--suite DIR` | The suite directory (default: this directory) |
| `--out FILE` | Write the JSON report the dashboard reads |
| `--results FILE` | Write every case's actual result, for the libxml2 comparison |
| `--min-pass-rate PCT` | The gate (default 90): the whole suite and every section must reach it |
| `--commit SHA` | The commit to record (default `$GITHUB_SHA`, else `git rev-parse HEAD`) |
| `--paths XML` | Print every node of a document with its canonical path, then exit |

The exit status is 0 when the gate passes, 1 when it fails and 2 when the
arguments or the suite are wrong. `cargo test -p jits-xslt-conformance` also
loads the suite, checks that the cases use every axis, node test,
abbreviation, operator and core function, and checks the gate.

## Case format

A section file has a `section` title, a `spec` link, a `note`, `defaults`
(`doc`, `context` and `namespaces` that every case inherits) and `cases`.
Each case is one JSON object:

| Key | Required | Meaning |
| :--- | :--- | :--- |
| `id` | yes | Unique across the suite: the spec section, then what the case checks |
| `spec` | yes | The section of the Recommendation that defines the result, such as `2.4` or `4.2`, or `limits` |
| `expr` | yes | The expression |
| `expect` | yes | Exactly one of `nodes`, `string`, `number`, `boolean` or `error` (see below) |
| `doc` | no | The document in `documents/` (default: the section's) |
| `context` | no | An expression that selects the one context node, evaluated from the root (default `/`) |
| `position`, `size` | no | The context position and size (default 1 and 1) |
| `namespaces` | no | Prefix bindings, added to the section's |
| `variables` | no | `{"name": {"string": ...}}`, `{"number": ...}`, `{"boolean": ...}` or `{"nodes": "expression", "doc": "file"}` |
| `more_docs` | no | More documents for node-sets that span documents (reached through `nodes` variables) |
| `limits` | no | `max_steps`, `max_node_set_size`, `max_depth` for the evaluation |
| `parse_limits` | no | `max_input_bytes`, `max_depth` for parsing |
| `skip` | no | Why the case is not run; it then counts as skipped |
| `libxml2` | no | Why libxml2's result cannot be compared with this case's |
| `note` | no | Anything a reader needs to see why the result is right |

The loader rejects unknown keys, so a misspelt key fails the run instead of
quietly testing something else.

### Expected results

- `nodes`: the canonical path of every node, in document order. Paths name
  each step the way `--paths` prints it: `/doc/chapter[2]/para[1]`,
  `/doc/chapter[1]/@id`, `/doc/chapter[1]/para[1]/text()[2]`,
  `/doc/comment()`, `/processing-instruction(prolog-pi)`,
  `/doc/namespace::xml`, `/root/namespace::#default` for the default
  namespace. `[n]` appears only when a parent has more than one child with
  the same step. Nodes of a `more_docs` document start with its file name,
  as in `other.xml:/other/x[1]`. The order of a node's namespace nodes and
  of its attributes is implementation-dependent (§5), so the comparison
  sorts each such run by name.
- `string` and `boolean`: compared exactly.
- `number`: compared exactly, bit for bit, except that NaN equals NaN.
  JSON cannot write some numbers, so the strings `"NaN"`, `"Infinity"`,
  `"-Infinity"` and `"-0"` stand for them. `0` and `-0` differ, so the cases
  can check where IEEE 754 gives a negative zero.
- `error`: one of `syntax`, `parse-limit`, `undefined-variable`,
  `unknown-function`, `arity`, `type`, `undeclared-prefix`, `step-limit`,
  `node-set-limit` and `depth-limit`.

## Adding a case

1. Pick the section file for the part of the specification that defines the
   result, and an id that starts with that section's number.
2. If a document needs a new node, add it to the document the section uses,
   and run `--paths` on it to see the paths of every node. Adding nodes can
   change counts in other cases, so run the whole suite afterwards.
3. Work the expected result out from the specification, not from what
   jits-xslt returns, and quote the rule in `note` when it is not obvious.
4. Run the suite. A failing case is either a wrong expectation or a bug in
   the evaluator; a bug fix goes in its own `fix(xpath):` pull request with
   a regression test, under CONTRIBUTING.md rule 4.

## Comparing with libxml2

`scripts/diff_xpath_libxml2.py` runs every case through libxml2 (by way of
lxml) as well, and compares its result with jits-xslt's:

```bash
python3 -m pip install --require-hashes -r scripts/requirements-xpath-diff.txt
cargo build -p jits-xslt-conformance
python3 scripts/diff_xpath_libxml2.py --runner target/debug/xpath-conformance
```

The requirements file pins lxml 6.1.3, whose wheels bundle libxml2 2.14.6.
A case where the two engines differ must be listed in
`known_libxml2_divergences.json`, under an entry that quotes the rule of the
Recommendation libxml2 breaks and says what libxml2 does instead. The check
fails on a difference that is not listed, on a listed case that no longer
differs or is no longer compared, and on another libxml2 version than the
file's `libxml2` field. A case with a `libxml2` key is not compared, for the
reason the key gives (the jits-xslt limits, and the order of nodes from
different documents, which XPath 1.0 leaves open).

The same script evaluates every pure XPath expression of the real-world
corpus (`corpus/*.xsl`: no variables, no XSLT or extension functions) at the
root and at every element of each stylesheet's input document, through
`xpath-conformance --queries`. Every one of those results must match
libxml2's.

libxml2 is reached through lxml, which cannot set the context node, position
and size directly, so the script evaluates each expression `E` as
`(CONTEXT)[jits-probe:capture(E)]`, where an extension function receives
`E`'s value with `CONTEXT`'s node as the context node, at position 1 of 1.
lxml leaves the root node out of node-sets and returns namespace nodes
without their element, so node-sets are compared as their other nodes'
paths, their namespace nodes as (prefix, URI) pairs, and the number of root
nodes (`count(E)` minus the nodes lxml returned).

## The report

`--out` writes the keys `scripts/build_dashboard.py` reads from the XSLT
report (`suite`, `generated_at`, `pass_rate_pct`, `totals`, `categories`,
`skip_reasons`, `sample_failures`) and adds `commit`, `threshold_pct`,
`gate_passed`, `sections` (the `categories` counts again, in suite order),
`spec_sections` (counts per section of the Recommendation),
`coverage` (uses of every axis, node test, abbreviation, operator and core
function) and `failures` (every failed case with its expected and actual
result).
