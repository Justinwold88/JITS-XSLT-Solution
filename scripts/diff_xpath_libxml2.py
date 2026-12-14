#!/usr/bin/env python3
"""Differential check of jits-xslt-xpath against libxml2's XPath 1.0, through lxml.

Two comparisons, one JSON report:

1. The conformance suite (tests/conformance/xpath). libxml2 evaluates every
   case and its result is compared with jits-xslt's. Each difference must be
   listed in known_libxml2_divergences.json, with the rule of the XPath 1.0
   Recommendation that libxml2 breaks. A difference that is not listed fails
   the check, and so does a listed one that no longer happens (a stale entry).
2. The real-world corpus (corpus/*.xsl with their *.xml inputs). Every pure
   XPath expression in each stylesheet (no variables, no XSLT or extension
   functions) is evaluated by both engines at the root and at every element
   of the stylesheet's input document. Every result must match.

lxml cannot hand libxml2 a context node, position and size of our choosing,
so an expression E is evaluated as (CONTEXT)[jits-probe:capture(E)]. Inside
the predicate the context node is CONTEXT's one node, the position and size
are 1 and 1, and the extension function receives E's value. For the few
cases with another position and size, CONTEXT becomes a set of that many
nodes around the context node, filtered by position().

lxml leaves the root node out of the node-sets it returns, and returns
namespace nodes as (prefix, uri) pairs without their element. Node-sets are
therefore compared in three parts: the other nodes by canonical path, the
namespace nodes as a multiset of (prefix, uri) pairs, and the number of root
nodes, which is count(E) minus the nodes lxml returned.

Exit status: 0 when every difference is listed and the corpus matches, 1
when not, 2 when the check cannot run (lxml missing, the runner failing, or
a libxml2 other than the one the allowlist was verified against).
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import math
import re
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

try:
    from lxml import etree
except ImportError:  # pragma: no cover - reported to the user
    print(
        "diff_xpath_libxml2.py needs lxml: "
        "python3 -m pip install --require-hashes -r scripts/requirements-xpath-diff.txt",
        file=sys.stderr,
    )
    sys.exit(2)

PROBE_PREFIX = "jits-probe"
PROBE_URI = "urn:jits-xslt:diff-probe"
XSL_NS = "http://www.w3.org/1999/XSL/Transform"
XML_NS = "http://www.w3.org/XML/1998/namespace"

CORE_FUNCTIONS = {
    "last", "position", "count", "id", "local-name", "namespace-uri", "name",
    "string", "concat", "starts-with", "contains", "substring-before",
    "substring-after", "substring", "string-length", "normalize-space",
    "translate", "boolean", "not", "true", "false", "lang", "number", "sum",
    "floor", "ceiling", "round",
}
NODE_TYPES = {"node", "text", "comment", "processing-instruction"}
OPERATOR_NAMES = {"and", "or", "div", "mod"}

# Attributes of XSLT instructions that hold expressions, and those that hold
# patterns. Every XSLT 1.0 pattern is also an XPath expression.
EXPRESSION_ATTRIBUTES = ("select", "test", "use", "value")
PATTERN_ATTRIBUTES = ("match", "count", "from")
# Attributes of XSLT instructions that are attribute value templates.
XSL_AVT_ATTRIBUTES = {
    "element": ("name", "namespace"),
    "attribute": ("name", "namespace"),
    "processing-instruction": ("name",),
    "sort": ("lang", "data-type", "order", "case-order"),
    "number": ("format", "lang", "letter-value", "grouping-separator", "grouping-size"),
}

MAX_LISTED = 50

# ----- documents and canonical paths -----------------------------------------


def xml_parser() -> etree.XMLParser:
    """libxml2 reading documents the way jits-xslt's secure parser does:
    internal DTD subsets apply default attributes and declare ID attributes,
    internal entities are expanded, and nothing is fetched from the network."""
    return etree.XMLParser(
        attribute_defaults=True,
        no_network=True,
        resolve_entities=True,
        huge_tree=False,
    )


def element_name(node) -> str:
    local = etree.QName(node).localname
    return f"{node.prefix}:{local}" if node.prefix else local


def step_name(node) -> str:
    if isinstance(node, etree._Comment):
        return "comment()"
    if isinstance(node, etree._ProcessingInstruction):
        return f"processing-instruction({node.target})"
    return element_name(node)


def node_kind(node) -> str:
    if isinstance(node, etree._Comment):
        return "comment"
    if isinstance(node, etree._ProcessingInstruction):
        return "pi"
    return "element"


def top_level(node) -> list:
    """The children of the root node that `node` belongs to, in order.

    Nodes reach the probe through other documents' trees too (a variable can
    hold nodes of another document), and lxml then gives them the evaluating
    document's tree. So siblings are found by walking the nodes themselves,
    never through getroottree()."""
    while node.getparent() is not None:
        node = node.getparent()
    return list(reversed(list(node.itersiblings(preceding=True)))) + [node] + list(
        node.itersiblings()
    )


def children_of(parent, node) -> list:
    """The element, comment and PI children of `parent`, or the root node's
    children when `parent` is None (`node` is then one of them)."""
    return list(parent) if parent is not None else top_level(node)


def indexed(step: str, index: int, total: int) -> str:
    return step if total == 1 else f"{step}[{index}]"


def element_path(node) -> str:
    """The canonical path of an element, comment or PI (see
    crates/jits-xslt-conformance/src/paths.rs)."""
    parent = node.getparent()
    same = [
        c
        for c in children_of(parent, node)
        if node_kind(c) == node_kind(node) and step_name(c) == step_name(node)
    ]
    step = indexed(step_name(node), same.index(node) + 1, len(same))
    return (element_path(parent) if parent is not None else "") + "/" + step


def text_children(parent) -> list:
    """The text children of `parent` as (owner, is_tail) pairs, in order."""
    out = []
    if parent is None:
        return out
    if parent.text:
        out.append((parent, False))
    for child in parent:
        if child.tail:
            out.append((child, True))
    return out


def attribute_name(result) -> str:
    name = result.attrname
    if not name.startswith("{"):
        return name
    uri, local = name[1:].split("}", 1)
    if uri == XML_NS:
        return f"xml:{local}"
    owner = result.getparent()
    prefixes = sorted(p for p, u in owner.nsmap.items() if p and u == uri)
    return f"{prefixes[0]}:{local}" if prefixes else name


def string_result_path(item) -> str:
    owner = item.getparent()
    if item.is_attribute:
        return f"{element_path(owner)}/@{attribute_name(item)}"
    if item.is_text:
        parent, key = owner, (owner, False)
    else:
        parent, key = owner.getparent(), (owner, True)
    texts = text_children(parent)
    return f"{element_path(parent)}/{indexed('text()', texts.index(key) + 1, len(texts))}"


def lxml_node_key(item, documents: dict):
    """('ns', prefix, uri) for a namespace node, else ('node', path), with
    the document's name in front of a path outside the primary document.
    `documents` maps each document's first top-level node to its name, or to
    None for the primary document."""
    if isinstance(item, tuple):
        prefix, uri = item
        return ("ns", prefix or "#default", uri)
    if isinstance(item, etree._ElementUnicodeResult):
        path = string_result_path(item)
        anchor = top_level(item.getparent())[0]
    else:
        path = element_path(item)
        anchor = top_level(item)[0]
    for first, name in documents.items():
        if first is anchor:
            return ("node", path if name is None else f"{name}:{path}")
    # lxml hands back a node of another document as a copy without a parent
    # (it copies nodes whose document it has no proxy for), so where it was
    # is lost.
    raise NotComparable("lxml returns nodes of another document as parentless copies")


def sort_unordered_runs(paths: list[str]) -> list[str]:
    """Sorts each run of attributes of one element by name: their order is
    implementation-dependent (XPath 1.0 §5)."""
    out: list[str] = []
    i = 0
    while i < len(paths):
        owner = paths[i].rsplit("/@", 1)[0] if "/@" in paths[i] else None
        j = i + 1
        while owner is not None and j < len(paths) and paths[j].startswith(owner + "/@"):
            j += 1
        out.extend(sorted(paths[i:j]))
        i = j
    return out

# ----- results ----------------------------------------------------------------


def same_number(a: float, b: float) -> bool:
    if math.isnan(a) or math.isnan(b):
        return math.isnan(a) and math.isnan(b)
    return a == b and math.copysign(1.0, a) == math.copysign(1.0, b)


def json_number(value) -> float:
    if isinstance(value, str):
        return {"NaN": math.nan, "Infinity": math.inf, "-Infinity": -math.inf, "-0": -0.0}[value]
    return float(value)


def show_number(n: float):
    if math.isnan(n):
        return "NaN"
    if math.isinf(n):
        return "Infinity" if n > 0 else "-Infinity"
    if n == 0 and math.copysign(1.0, n) < 0:
        return "-0"
    return n


def normalize_ours(result: dict) -> dict:
    """jits-xslt's result, from the runner's results file."""
    if "error" in result:
        return {"error": result["error"]}
    if "string" in result:
        return {"string": result["string"]}
    if "boolean" in result:
        return {"boolean": result["boolean"]}
    if "number" in result:
        return {"number": json_number(result["number"])}
    roots, namespaces, nodes = 0, [], []
    for path, value in zip(result["nodes"], result["values"]):
        if path == "/" or path.endswith(":/"):
            roots += 1
        elif "/namespace::" in path:
            namespaces.append((path.rsplit("namespace::", 1)[1], value))
        else:
            nodes.append(path)
    return {"nodes": sort_unordered_runs(nodes), "namespaces": sorted(namespaces), "roots": roots}


def normalize_lxml(value, count: float | None, documents: dict) -> dict:
    """libxml2's result, as lxml hands it to the capture function."""
    if isinstance(value, bool):
        return {"boolean": value}
    if isinstance(value, float):
        return {"number": value}
    if isinstance(value, str):
        return {"string": str(value)}
    namespaces, nodes = [], []
    for item in value:
        key = lxml_node_key(item, documents)
        if key[0] == "ns":
            namespaces.append((key[1], key[2]))
        else:
            nodes.append(key[1])
    roots = int(count) - len(value) if count is not None else 0
    return {"nodes": sort_unordered_runs(nodes), "namespaces": sorted(namespaces), "roots": roots}


def same_result(a: dict, b: dict) -> bool:
    if a.keys() != b.keys():
        return False
    if "number" in a:
        return same_number(a["number"], b["number"])
    return a == b


def show(result: dict) -> dict:
    """A result for the report: numbers the way the case files write them."""
    if "number" in result:
        return {"number": show_number(result["number"])}
    if "nodes" in result:
        shown = {"nodes": result["nodes"]}
        if result["namespaces"]:
            shown["namespaces"] = [list(pair) for pair in result["namespaces"]]
        if result["roots"]:
            shown["roots"] = result["roots"]
        return shown
    return dict(result)


LXML_ERRORS = [
    ("Unregistered function", "unknown-function"),
    ("Undefined variable", "undefined-variable"),
    ("Invalid type", "type"),
    ("Invalid number of arguments", "arity"),
    ("Undefined namespace prefix", "undeclared-prefix"),
]


def lxml_error_kind(error: Exception) -> str:
    if isinstance(error, etree.XPathSyntaxError):
        return "syntax"
    message = str(error)
    for text, kind in LXML_ERRORS:
        if text in message:
            return kind
    return f"other: {message}"

# ----- evaluating with libxml2 --------------------------------------------------


class Probe:
    """Evaluates expressions with libxml2 at a chosen context."""

    def __init__(self) -> None:
        self.captured: list = []

        def capture(_context, value):
            self.captured.append(value)
            return True

        self.extensions = {(PROBE_URI, "capture"): capture}

    def value_at(self, tree, context: str, expr: str, namespaces: dict, variables: dict,
                 position: int = 1, size: int = 1):
        """E's value with CONTEXT's node as the context node and the given
        position and size. libxml2's errors come out as lxml's exceptions."""
        ns = dict(namespaces)
        ns[PROBE_PREFIX] = PROBE_URI
        # Compiling E on its own first reports E's own syntax errors, which
        # the wrapper could turn into others (an empty E would become a call
        # with no arguments).
        etree.XPath(expr, namespaces=ns)
        if (position, size) == (1, 1):
            wrapper = f"({context})[{PROBE_PREFIX}:capture({expr})]"
        else:
            around = (
                f"({context})/preceding::node()[position() < {position}] | ({context})"
                f" | ({context})/following::node()[position() <= {size - position}]"
            )
            count = etree.XPath(f"count({around})", namespaces=ns)(tree.getroot())
            if count != size:
                raise NotComparable(
                    f"no {size} nodes around the context to give it position {position}"
                )
            wrapper = f"({around})[position() = {position} and {PROBE_PREFIX}:capture({expr})]"
        self.captured = []
        etree.XPath(wrapper, namespaces=ns, extensions=self.extensions)(
            tree.getroot(), **variables
        )
        if len(self.captured) != 1:
            raise NotComparable(f"the context {context!r} does not select exactly one node")
        return self.captured[0]

    def result(self, tree, documents: dict, context: str, expr: str, namespaces: dict,
               variables: dict, position: int = 1, size: int = 1) -> dict:
        """E's result, normalized for comparison; `documents` is as for
        lxml_node_key()."""
        try:
            value = self.value_at(tree, context, expr, namespaces, variables, position, size)
            count = None
            if isinstance(value, list):
                count = self.value_at(
                    tree, context, f"count({expr})", namespaces, variables, position, size
                )
            return normalize_lxml(value, count, documents)
        except (etree.XPathError, etree.XPathResultError) as error:
            return {"error": lxml_error_kind(error)}


class NotComparable(Exception):
    """libxml2 cannot be given this case's input."""

# ----- the suite ----------------------------------------------------------------


def load_suite(suite_dir: Path) -> list[dict]:
    manifest = json.loads((suite_dir / "suite.json").read_text(encoding="utf-8"))
    cases = []
    for file in manifest["sections"]:
        section = json.loads((suite_dir / file).read_text(encoding="utf-8"))
        defaults = section.get("defaults", {})
        for case in section["cases"]:
            merged = dict(case)
            merged.setdefault("doc", defaults.get("doc"))
            merged.setdefault("context", defaults.get("context", "/"))
            namespaces = dict(defaults.get("namespaces", {}))
            namespaces.update(case.get("namespaces", {}))
            merged["namespaces"] = namespaces
            merged["section"] = section["section"]
            cases.append(merged)
    return cases


def run_runner(args: list[str]) -> None:
    """Runs xpath-conformance; if it fails, the check cannot run (exit 2)."""
    done = subprocess.run(args, capture_output=True, text=True, check=False)
    if done.returncode != 0:
        print(
            f"diff_xpath_libxml2.py: {' '.join(args)} failed "
            f"(exit {done.returncode}):\n{done.stdout}{done.stderr}",
            file=sys.stderr,
        )
        raise SystemExit(2)


def lxml_variables(case: dict, trees: dict, probe: Probe) -> dict:
    """The case's variables as lxml takes them: node-sets as lists of
    elements, selected from the root of their document."""
    variables = {}
    for name, binding in case.get("variables", {}).items():
        if "nodes" in binding:
            doc = binding.get("doc", case["doc"])
            try:
                nodes = probe.value_at(trees[doc], "/", binding["nodes"], case["namespaces"], {})
            except etree.XPathError as error:
                raise NotComparable(f"libxml2 cannot select ${name}: {error}") from error
            if not isinstance(nodes, list) or not all(
                isinstance(n, etree._Element) for n in nodes
            ):
                raise NotComparable(f"${name} does not hold elements only")
            variables[name] = nodes
        elif "number" in binding:
            variables[name] = json_number(binding["number"])
        else:
            (value,) = binding.values()
            variables[name] = value
    return variables


def compare_suite(suite_dir: Path, runner: Path, work: Path, allowlist: dict) -> dict:
    results_file = work / "suite-results.json"
    run_runner([str(runner), "--suite", str(suite_dir), "--results", str(results_file),
                "--min-pass-rate", "0"])
    ours = {c["id"]: c["result"] for c in json.loads(results_file.read_text())["cases"]}

    listed: dict[str, dict] = {}
    for entry in allowlist["divergences"]:
        for case_id in entry["cases"]:
            listed[case_id] = entry

    probe = Probe()
    trees: dict[str, etree._ElementTree] = {}

    def tree(name: str):
        if name not in trees:
            trees[name] = etree.parse(str(suite_dir / "documents" / name), xml_parser())
        return trees[name]

    cases = load_suite(suite_dir)
    counts = Counter()
    not_comparable: Counter = Counter()
    unexplained, explained, stale = [], [], []
    seen_ids, compared_ids = set(), set()
    for case in cases:
        case_id = case["id"]
        seen_ids.add(case_id)
        if "skip" in case:
            counts["skipped"] += 1
            continue
        if "libxml2" in case:
            counts["not_comparable"] += 1
            not_comparable[case["libxml2"]] += 1
            continue
        for doc in [case["doc"], *case.get("more_docs", [])]:
            tree(doc)
        try:
            variables = lxml_variables(case, trees, probe)
            documents = {top_level(tree(case["doc"]).getroot())[0]: None}
            for doc in case.get("more_docs", []):
                documents[top_level(tree(doc).getroot())[0]] = doc
            theirs = probe.result(
                trees[case["doc"]], documents, case["context"],
                case["expr"], case["namespaces"], variables,
                case.get("position", 1), case.get("size", 1),
            )
        except NotComparable as reason:
            counts["not_comparable"] += 1
            not_comparable[f"harness: {reason}"] += 1
            continue
        counts["compared"] += 1
        compared_ids.add(case_id)
        mine = normalize_ours(ours[case_id])
        entry = listed.get(case_id)
        if same_result(mine, theirs):
            counts["matched"] += 1
            if entry is not None:
                stale.append({"entry": entry["id"], "case": case_id,
                              "why": "libxml2 and jits-xslt now agree"})
            continue
        record = {"id": case_id, "section": case["section"], "expr": case["expr"],
                  "jits": show(mine), "libxml2": show(theirs)}
        if entry is None:
            counts["unexplained"] += 1
            unexplained.append(record)
        else:
            counts["explained"] += 1
            explained.append({**record, "explained_by": entry["id"]})
    for case_id, entry in listed.items():
        if case_id not in seen_ids:
            stale.append({"entry": entry["id"], "case": case_id, "why": "no such case"})
        elif case_id not in compared_ids:
            stale.append({"entry": entry["id"], "case": case_id,
                          "why": "the case is not compared with libxml2"})

    known = []
    for entry in allowlist["divergences"]:
        hits = [r["id"] for r in explained if r["explained_by"] == entry["id"]]
        known.append({"id": entry["id"], "summary": entry["summary"], "spec": entry["spec"],
                      "spec_url": entry.get("spec_url", ""), "cases": hits})
    return {
        "cases": len(cases),
        "compared": counts["compared"],
        "matched": counts["matched"],
        "explained": counts["explained"],
        "unexplained": counts["unexplained"],
        "not_comparable": counts["not_comparable"],
        "skipped": counts["skipped"],
        "not_comparable_reasons": dict(sorted(not_comparable.items())),
        "known_divergences": known,
        "unexplained_cases": unexplained,
        "explained_cases": explained,
        "stale": stale,
    }

# ----- the corpus -----------------------------------------------------------------

TOKEN = re.compile(
    r"""(?P<literal>"[^"]*"|'[^']*')
      |(?P<number>\d+(?:\.\d*)?|\.\d+)
      |(?P<name>[^\W\d][\w.\-]*(?::[^\W\d][\w.\-]*)?)
      |(?P<axis>::)
      |(?P<space>\s+)
      |(?P<other>.)""",
    re.VERBOSE | re.DOTALL,
)
VALUE_END = {"literal", "number", "name", ")", "]", ".", "..", "*"}


def calls_and_variables(expr: str) -> tuple[list[str], bool]:
    """The functions `expr` calls and whether it uses a variable, following
    the disambiguation rules of §3.7."""
    tokens = []
    for match in TOKEN.finditer(expr):
        kind = match.lastgroup
        text = match.group()
        if kind != "space":
            tokens.append((kind, text))
    calls, variable = [], False
    previous = None
    for i, (kind, text) in enumerate(tokens):
        following = tokens[i + 1][1] if i + 1 < len(tokens) else None
        if kind == "other" and text == "$":
            variable = True
        if kind == "name":
            ends_value = previous is not None and (
                previous[0] in ("literal", "number")
                or (previous[0] == "name" and previous[1] not in OPERATOR_NAMES)
                or previous[1] in (")", "]", ".", "*")
            )
            if text in OPERATOR_NAMES and ends_value:
                previous = ("operator", text)
                continue
            if following == "(" and text not in NODE_TYPES:
                calls.append(text)
        previous = (kind, text)
    return calls, variable


def avt_expressions(value: str) -> list[str]:
    """The expressions in an attribute value template."""
    out = []
    i = 0
    while i < len(value):
        if value.startswith("{{", i) or value.startswith("}}", i):
            i += 2
            continue
        if value[i] == "{":
            j, quote = i + 1, None
            while j < len(value):
                ch = value[j]
                if quote:
                    if ch == quote:
                        quote = None
                elif ch in "'\"":
                    quote = ch
                elif ch == "}":
                    break
                j += 1
            out.append(value[i + 1 : j])
            i = j + 1
            continue
        i += 1
    return out


def stylesheet_expressions(xsl: Path) -> tuple[list[dict], Counter]:
    """The pure expressions of a stylesheet (deduplicated), and why the
    others are not pure."""
    sheet = etree.parse(str(xsl), etree.XMLParser(no_network=True, resolve_entities=False))
    found: dict[tuple, dict] = {}
    impure: Counter = Counter()

    def add(expr: str, where: str, element) -> None:
        expr = expr.strip()
        if not expr:
            return
        calls, variable = calls_and_variables(expr)
        if variable:
            impure["uses a variable"] += 1
            return
        other = [name for name in calls if name not in CORE_FUNCTIONS]
        if other:
            impure[f"calls {other[0]}()"] += 1
            return
        namespaces = {p: u for p, u in element.nsmap.items() if p}
        key = (expr, tuple(sorted(namespaces.items())))
        if key not in found:
            found[key] = {"expr": expr, "namespaces": namespaces, "where": where,
                          "line": element.sourceline}

    for element in sheet.iter(etree.Element):
        qname = etree.QName(element)
        if qname.namespace == XSL_NS:
            for attribute in EXPRESSION_ATTRIBUTES + PATTERN_ATTRIBUTES:
                if attribute in element.attrib:
                    add(element.attrib[attribute], f"xsl:{qname.localname}/@{attribute}", element)
            for attribute in XSL_AVT_ATTRIBUTES.get(qname.localname, ()):
                for expr in avt_expressions(element.attrib.get(attribute, "")):
                    add(expr, f"xsl:{qname.localname}/@{attribute} {{}}", element)
        else:
            for name, value in element.attrib.items():
                if etree.QName(name).namespace == XSL_NS:
                    continue
                for expr in avt_expressions(value):
                    add(expr, f"{element_name(element)}/@{etree.QName(name).localname} {{}}",
                        element)
    return list(found.values()), impure

def compare_corpus(corpus_dir: Path, runner: Path, work: Path) -> dict:
    pairs = [(xsl, xsl.with_suffix(".xml")) for xsl in sorted(corpus_dir.glob("*.xsl"))]
    pairs = [(xsl, xml) for xsl, xml in pairs if xml.exists()]
    queries, plans = [], []
    impure_total: Counter = Counter()
    expressions = 0
    contexts = 0
    for xsl, xml in pairs:
        tree = etree.parse(str(xml), xml_parser())
        elements = len(tree.getroot().xpath("//*"))
        found, impure = stylesheet_expressions(xsl)
        impure_total.update(impure)
        expressions += len(found)
        where = ["/"] + [f"(//*)[{i}]" for i in range(1, elements + 1)]
        contexts += len(where)
        for c, context in enumerate(where):
            # Which node each context is: both engines must agree on it.
            check = f"{xml.stem}@{c}"
            queries.append({"id": check, "doc": xml.name, "context": context, "expr": "."})
            plans.append({"id": check, "tree": tree, "xml": xml, "context": context,
                          "expr": ".", "namespaces": {}, "stylesheet": xsl.name,
                          "where": "context"})
            for n, item in enumerate(found):
                query_id = f"{xsl.stem}#{n}@{c}"
                queries.append({"id": query_id, "doc": xml.name, "context": context,
                                "namespaces": item["namespaces"], "expr": item["expr"]})
                plans.append({"id": query_id, "tree": tree, "xml": xml, "context": context,
                              "expr": item["expr"], "namespaces": item["namespaces"],
                              "stylesheet": xsl.name,
                              "where": f"{item['where']} (line {item['line']})"})

    query_file = work / "corpus-queries.json"
    query_file.write_text(
        json.dumps({"documents": str(corpus_dir.resolve()), "queries": queries}, indent=1),
        encoding="utf-8",
    )
    results_file = work / "corpus-results.json"
    run_runner([str(runner), "--queries", str(query_file), "--query-results", str(results_file)])
    ours = {r["id"]: r["result"] for r in json.loads(results_file.read_text())["results"]}

    probe = Probe()
    matched, mismatches = 0, []
    for plan in plans:
        documents = {top_level(plan["tree"].getroot())[0]: None}
        theirs = probe.result(plan["tree"], documents, plan["context"], plan["expr"],
                              plan["namespaces"], {})
        mine = normalize_ours(ours[plan["id"]])
        if same_result(mine, theirs):
            matched += 1
        else:
            mismatches.append({"stylesheet": plan["stylesheet"], "where": plan["where"],
                               "context": plan["context"], "expr": plan["expr"],
                               "jits": show(mine), "libxml2": show(theirs)})
    total = len(plans)
    return {
        "stylesheets": len(pairs),
        "expressions": expressions,
        "not_pure": dict(sorted(impure_total.items())),
        "contexts": contexts,
        "evaluations": total,
        "matched": matched,
        "mismatched": len(mismatches),
        "parity_pct": round(matched * 100.0 / total, 2) if total else 0.0,
        "mismatches": mismatches[:MAX_LISTED],
    }

# ----- the report -----------------------------------------------------------------


def display_path(path: Path, repo: Path) -> str:
    try:
        return str(path.resolve().relative_to(repo))
    except ValueError:
        return str(path)


def libxml2_version() -> str:
    return ".".join(str(part) for part in etree.LIBXML_VERSION)


def summary(report: dict) -> str:
    suite, corpus = report["suite"], report["corpus"]
    lines = [
        f"libxml2 {report['reference']['libxml2']} (lxml {report['reference']['lxml']}) "
        f"against jits-xslt-xpath",
        f"  suite: {suite['compared']} cases compared, {suite['matched']} match, "
        f"{suite['explained']} differ as listed, {suite['unexplained']} differ unexplained, "
        f"{suite['not_comparable']} not comparable, {suite['skipped']} skipped",
    ]
    for entry in suite["known_divergences"]:
        lines.append(f"    listed {entry['id']}: {len(entry['cases'])} cases")
    for record in suite["unexplained_cases"]:
        lines.append(
            f"  UNEXPLAINED {record['id']}: {record['expr']}\n"
            f"    jits-xslt {json.dumps(record['jits'], ensure_ascii=False)}\n"
            f"    libxml2   {json.dumps(record['libxml2'], ensure_ascii=False)}"
        )
    for record in suite["stale"]:
        lines.append(f"  STALE {record['entry']} lists {record['case']}: {record['why']}")
    lines.append(
        f"  corpus: {corpus['expressions']} pure expressions from {corpus['stylesheets']} "
        f"stylesheets at {corpus['contexts']} contexts: {corpus['matched']} of "
        f"{corpus['evaluations']} evaluations match ({corpus['parity_pct']:.2f}%)"
    )
    for record in corpus["mismatches"]:
        lines.append(
            f"  MISMATCH {record['stylesheet']} {record['where']} at {record['context']}: "
            f"{record['expr']}\n"
            f"    jits-xslt {json.dumps(record['jits'], ensure_ascii=False)}\n"
            f"    libxml2   {json.dumps(record['libxml2'], ensure_ascii=False)}"
        )
    lines.append("Differential check: " + ("passed" if report["passed"] else "FAILED"))
    return "\n".join(lines)


def main() -> int:
    repo = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--runner", type=Path, required=True,
                        help="the xpath-conformance binary")
    parser.add_argument("--suite", type=Path, default=repo / "tests/conformance/xpath")
    parser.add_argument("--allowlist", type=Path,
                        help="default: known_libxml2_divergences.json in the suite")
    parser.add_argument("--corpus", type=Path, default=repo / "corpus")
    parser.add_argument("--out", type=Path, help="write the JSON report here")
    parser.add_argument("--commit", default="", help="the commit to record")
    args = parser.parse_args()

    allowlist_file = args.allowlist or args.suite / "known_libxml2_divergences.json"
    allowlist = json.loads(allowlist_file.read_text(encoding="utf-8"))
    if allowlist.get("version") != 1:
        print(f"{allowlist_file}: unknown format version {allowlist.get('version')}",
              file=sys.stderr)
        return 2
    running = libxml2_version()
    if allowlist.get("libxml2") != running:
        print(
            f"{allowlist_file} was verified against libxml2 {allowlist.get('libxml2')}, "
            f"but lxml here uses libxml2 {running}. Install the pinned lxml "
            "(scripts/requirements-xpath-diff.txt), or re-verify every entry against "
            f"libxml2 {running} and update the file's \"libxml2\" field.",
            file=sys.stderr,
        )
        return 2

    with tempfile.TemporaryDirectory(prefix="xpath-diff-") as tmp:
        work = Path(tmp)
        suite = compare_suite(args.suite, args.runner, work, allowlist)
        corpus = compare_corpus(args.corpus, args.runner, work)

    passed = suite["unexplained"] == 0 and not suite["stale"] and corpus["mismatched"] == 0
    report = {
        "generated_at": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "commit": args.commit,
        "reference": {"libxml2": running, "lxml": etree.__version__},
        "allowlist": {"file": display_path(allowlist_file, repo),
                      "version": allowlist["version"], "libxml2": allowlist["libxml2"],
                      "entries": len(allowlist["divergences"])},
        "passed": passed,
        "suite": suite,
        "corpus": corpus,
    }
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n",
                            encoding="utf-8")
    print(summary(report))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
