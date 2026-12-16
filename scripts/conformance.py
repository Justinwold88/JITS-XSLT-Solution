#!/usr/bin/env python3
"""Conformance runner for JITS-XSLT-Solution.

Executes applicable XSLT 1.0 test cases from the W3C XSLT test collection
(w3c/xslt30-test, downloaded on demand and never committed) and/or an OASIS
XSLT 1.0 catalog directory, emitting a structured JSON report for the static
conformance dashboard.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import re
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from collections import defaultdict
from pathlib import Path

try:
    from lxml import etree as LXML_ET
except ImportError:
    LXML_ET = None

W3C_CATALOG_NS = "http://www.w3.org/2012/10/xslt-test-catalog"
W3C_NS = {"t": W3C_CATALOG_NS}

_XML_DECL_RE = re.compile(r"^\s*<\?xml\b[^?]*\?>\s*")
_HTML_VOID_TAG_RE = re.compile(
    r"<(area|base|br|col|embed|hr|img|input|link|meta|param|source|track|wbr)(\b[^>]*)?(?<!/)>",
    re.IGNORECASE,
)
_WRAPPER_OPEN = "<_jits_c14n_root_>"
_WRAPPER_CLOSE = "</_jits_c14n_root_>"
_POST10_SYNTAX_RES = [
    ("XPath 2.0 range operator (to)", re.compile(r"select\s*=\s*['\"][^'\"]*\b\d+\s+to\s+\d+\b")),
    ("XSLT 2.0 sequence type (as=)", re.compile(r"<xsl:(?:variable|param|template|function|with-param)\b[^>]*\bas\s*=")),
    ("XSLT 2.0 mode (#all/#default)", re.compile(r"\bmode\s*=\s*['\"]#")),
    ("XPath 2.0 wildcard (*:name)", re.compile(r"\*:[A-Za-z_]")),
    ("XSLT 2.0 instruction (xsl:namespace)", re.compile(r"<xsl:namespace\b")),
    ("XPath 2.0 instance of operator", re.compile(r"\binstance\s+of\b")),
    ("XPath 3.0 EQName (Q{...})", re.compile(r"\bQ\{[^}]*\}[A-Za-z_]")),
]
_XPATH_ATTR_RE = re.compile(
    r"\b(?:select|test|use|value|match)\s*=\s*(?:'([^']*)'|\"([^\"]*)\")"
)
_INNER_STR_RE = re.compile(r"'[^']*'|\"[^\"]*\"")
_POST10_XPATH_RES = [
    (
        "XPath 2.0 scientific-notation literal",
        re.compile(r"(?<![A-Za-z0-9_.-])(?:\d+(?:\.\d*)?|\.\d+)[eE][+-]?\d+(?![A-Za-z0-9_.-])"),
    ),
    (
        "XPath 2.0 function (doc/doc-available)",
        re.compile(r"(?<![A-Za-z0-9_:-])\bdoc(?:-available)?\s*\("),
    ),
]


def _stylesheet_version_skip(xsl_path: Path, ts_name: str) -> str | None:
    if ts_name == "version":
        return None
    try:
        body = xsl_path.read_text(encoding="utf-8", errors="replace")[:16384]
    except OSError:
        return None
    if "fallback" in body:
        return None
    for label, rx in _POST10_SYNTAX_RES:
        if rx.search(body):
            return label
    for m in _XPATH_ATTR_RE.finditer(body):
        expr = m.group(1) if m.group(1) is not None else m.group(2)
        stripped = _INNER_STR_RE.sub(" ", expr)
        for label, rx in _POST10_XPATH_RES:
            if rx.search(stripped):
                return label
    return None

_POST_10_FEATURES = frozenset(
    {
        "schema_aware",
        "streaming",
        "higher_order_functions",
        "XSLT_3.0",
        "XPath_3.1",
        "dynamic_evaluation",
    }
)


def _local_tag(tag: str) -> str:
    """Return the local name of an ElementTree tag."""
    if "}" in tag:
        return tag.rsplit("}", 1)[1]
    return tag


def _strip_bom_and_xml_decl(text: str) -> str:
    """Strip a leading UTF-8 BOM and optional XML declaration."""
    cleaned = text.lstrip("\ufeff")
    return _XML_DECL_RE.sub("", cleaned, count=1)


def canonicalize_xml(text: str) -> str | None:
    """Canonicalize an XML document or well-balanced XML fragment via C14N.

    Returns the canonicalized inner XML string, or None if the input is not
    parseable as XML (for example, HTML 4.01 or plain text output).
    """
    body = _strip_bom_and_xml_decl(text).strip()
    if not body:
        return ""

    wrapped = f"{_WRAPPER_OPEN}{body}{_WRAPPER_CLOSE}"
    try:
        c14n = ET.canonicalize(wrapped, strip_text=False)
        if c14n.startswith(_WRAPPER_OPEN) and c14n.endswith(_WRAPPER_CLOSE):
            return c14n[len(_WRAPPER_OPEN) : -len(_WRAPPER_CLOSE)]
        return c14n
    except ET.ParseError:
        pass

    # Fallback for full documents with a DOCTYPE prolog that cannot be wrapped.
    try:
        return ET.canonicalize(body, strip_text=False)
    except ET.ParseError:
        return None


def extract_string_value(text: str) -> str:
    """Extract the XPath string value of an XML fragment, or raw text if non-XML."""
    body = _strip_bom_and_xml_decl(text)
    if not body:
        return ""
    try:
        root = ET.fromstring(f"{_WRAPPER_OPEN}{body}{_WRAPPER_CLOSE}")
        return "".join(root.itertext())
    except ET.ParseError:
        return body


def _normalize_space(text: str) -> str:
    return " ".join(text.split())


def _is_unimplemented_stderr(stderr: str) -> bool:
    lowered = stderr.lower()
    return "not yet implemented" in lowered or "is not implemented" in lowered


def _regex_flags(flag_str: str) -> int:
    flags = 0
    if "i" in flag_str:
        flags |= re.IGNORECASE
    if "m" in flag_str:
        flags |= re.MULTILINE
    if "s" in flag_str:
        flags |= re.DOTALL
    if "x" in flag_str:
        flags |= re.VERBOSE
    return flags


def _evaluate_xpath1_assert(expr: str, stdout: str) -> tuple[bool, str]:
    """Conservatively evaluate a W3C <assert> XPath 1.0 expression using lxml.

    Returns (passed, failure_reason). Rejects XPath 2.0/3.0 syntax or parse
    failures cleanly without false positives.
    """
    if LXML_ET is None:
        return False, "unsupported assertion: assert (lxml unavailable)"

    expr_clean = expr.strip()
    if not expr_clean:
        return False, "empty assert expression"

    body = _strip_bom_and_xml_decl(stdout).strip()
    parser = LXML_ET.XMLParser(resolve_entities=False, no_network=True, recover=False)
    try:
        doc = LXML_ET.fromstring(body.encode("utf-8"), parser=parser)
        tree = doc.getroottree()
    except Exception:
        # Try fragment wrapper for multi-root or text-only XML fragments.
        try:
            wrapped = f"{_WRAPPER_OPEN}{body}{_WRAPPER_CLOSE}".encode("utf-8")
            doc = LXML_ET.fromstring(wrapped, parser=parser)
            tree = doc.getroottree()
        except Exception as exc:
            # HTML output (XSLT 1.0 §16.2) leaves void elements like <meta> unclosed.
            closed = _HTML_VOID_TAG_RE.sub(lambda m: f"<{m.group(1)}{m.group(2) or ''}/>", body)
            if closed != body:
                try:
                    doc = LXML_ET.fromstring(closed.encode("utf-8"), parser=parser)
                    tree = doc.getroottree()
                except Exception:
                    try:
                        wrapped_html = f"{_WRAPPER_OPEN}{closed}{_WRAPPER_CLOSE}".encode("utf-8")
                        doc = LXML_ET.fromstring(wrapped_html, parser=parser)
                        tree = doc.getroottree()
                    except Exception:
                        return False, f"assert XML parse failed: {exc}"
            else:
                return False, f"assert XML parse failed: {exc}"

    try:
        result = tree.xpath(expr_clean)
    except Exception as exc:
        return False, f"unsupported assert xpath: {exc}"

    if isinstance(result, bool):
        return (True, "") if result else (False, f"assert failed: {expr_clean}")
    if isinstance(result, (int, float)):
        return (True, "") if (result != 0 and result == result) else (False, f"assert failed: {expr_clean}")
    if isinstance(result, (str, bytes)):
        return (True, "") if len(result) > 0 else (False, f"assert failed: {expr_clean}")
    if isinstance(result, list):
        return (True, "") if len(result) > 0 else (False, f"assert failed: {expr_clean}")
    return (True, "") if bool(result) else (False, f"assert failed: {expr_clean}")


def evaluate_assertion(
    assertion: ET.Element,
    returncode: int,
    stdout: str,
    stderr: str,
    test_set_dir: Path,
) -> tuple[bool, str]:
    """Evaluate a W3C catalog assertion element against a process result.

    Returns (passed, failure_reason). Conservative by design: unsupported
    XPath 2.0/3.0 assertion types return False rather than false positives.
    """
    tag = _local_tag(assertion.tag)

    if tag == "all-of":
        children = list(assertion)
        if not children:
            return False, "empty all-of assertion"
        for child in children:
            ok, reason = evaluate_assertion(child, returncode, stdout, stderr, test_set_dir)
            if not ok:
                return False, reason
        return True, ""

    if tag == "any-of":
        children = list(assertion)
        if not children:
            return False, "empty any-of assertion"
        last_reason = "output mismatch"
        for child in children:
            ok, reason = evaluate_assertion(child, returncode, stdout, stderr, test_set_dir)
            if ok:
                return True, ""
            if reason:
                last_reason = reason
        return False, last_reason

    if tag == "not":
        children = list(assertion)
        if len(children) != 1:
            return False, "invalid <not> assertion"
        ok, reason = evaluate_assertion(children[0], returncode, stdout, stderr, test_set_dir)
        if not ok and reason.startswith("unsupported "):
            return False, reason
        return (not ok, "" if not ok else "negated assertion unexpectedly passed")

    if tag in {"error", "assert-serialization-error"}:
        if returncode != 0 and not _is_unimplemented_stderr(stderr):
            return True, ""
        if _is_unimplemented_stderr(stderr):
            return False, stderr.strip() or "unimplemented feature"
        return False, "expected error but transform succeeded"

    if returncode != 0:
        return False, stderr.strip() or f"non-zero exit ({returncode})"

    if tag == "assert-xml":
        expected_text = ""
        if "file" in assertion.attrib:
            exp_file = test_set_dir / assertion.attrib["file"]
            if not exp_file.exists():
                return False, f"missing expected file: {assertion.attrib['file']}"
            expected_text = exp_file.read_text(encoding="utf-8", errors="replace")
        elif assertion.text is not None:
            expected_text = assertion.text

        actual_c14n = canonicalize_xml(stdout)
        expected_c14n = canonicalize_xml(expected_text)
        if actual_c14n is not None and expected_c14n is not None:
            if actual_c14n == expected_c14n:
                return True, ""
            return False, "output mismatch"

        # Non-XML fallback (e.g., HTML 4.01 or text output).
        if _strip_bom_and_xml_decl(stdout).strip() == _strip_bom_and_xml_decl(expected_text).strip():
            return True, ""
        return False, "output mismatch"

    if tag == "assert-string-value":
        expected = assertion.text or ""
        actual = extract_string_value(stdout)
        if assertion.attrib.get("normalize-space") == "true":
            actual = _normalize_space(actual)
            expected = _normalize_space(expected)
        if actual == expected:
            return True, ""
        return False, "string-value mismatch"

    if tag == "assert-empty":
        if _strip_bom_and_xml_decl(stdout).strip() == "":
            return True, ""
        return False, "expected empty output"

    if tag in {"assert-serialization-matches", "serialization-matches"}:
        pattern = assertion.text or ""
        flags = _regex_flags(assertion.attrib.get("flags", ""))
        try:
            if re.search(pattern, stdout, flags) is not None:
                return True, ""
            return False, "serialization regex mismatch"
        except re.error as exc:
            return False, f"unsupported regex: {exc}"

    if tag == "assert":
        return _evaluate_xpath1_assert(assertion.text or "", stdout)

    if tag == "assert-message":
        children = list(assertion)
        if not children:
            return False, "empty assert-message assertion"
        messages = [line for line in stderr.splitlines() if line.strip()]
        if not messages:
            return False, "expected xsl:message output on stderr"
        candidates = messages + ([stderr.strip()] if len(messages) > 1 else [])
        last_reason = "message assertion failed"
        for msg in candidates:
            all_ok = True
            for child in children:
                ok, reason = evaluate_assertion(child, 0, msg, "", test_set_dir)
                if not ok:
                    all_ok = False
                    last_reason = reason
                    break
            if all_ok:
                return True, ""
        return False, last_reason

    if tag == "assert-serialization":
        expected_text = ""
        if "file" in assertion.attrib:
            exp_file = test_set_dir / assertion.attrib["file"]
            if not exp_file.exists():
                return False, f"missing expected file: {assertion.attrib['file']}"
            expected_text = exp_file.read_text(encoding="utf-8", errors="replace")
        elif assertion.text is not None:
            expected_text = assertion.text
        actual_norm = stdout.replace("\r\n", "\n")
        expected_norm = expected_text.replace("\r\n", "\n")
        if actual_norm == expected_norm or actual_norm.strip() == expected_norm.strip():
            return True, ""
        return False, "serialization mismatch"

    return False, f"unsupported assertion: {tag}"


def evaluate_result(
    result_el: ET.Element | None,
    returncode: int,
    stdout: str,
    stderr: str,
    test_set_dir: Path,
) -> tuple[bool, str]:
    """Evaluate the <result> element of a W3C catalog test case."""
    if result_el is None:
        return False, "missing <result> element"
    children = list(result_el)
    if not children:
        return False, "empty <result> element"
    for child in children:
        ok, reason = evaluate_assertion(child, returncode, stdout, stderr, test_set_dir)
        if not ok:
            return False, reason
    return True, ""


def is_xslt10_applicable(test_case: ET.Element, test_set: ET.Element) -> tuple[bool, str]:
    """Return (applicable, skip_reason) based on W3C catalog <dependencies>.

    Per the W3C catalog schema, every <spec> dependency declared on either the
    test-set or the test-case must be satisfied simultaneously (logical AND
    across <spec> elements, logical OR across whitespace-separated tokens
    within a single <spec value="...">).
    """
    spec_values: list[str] = []
    for parent in (test_set, test_case):
        deps = parent.find("t:dependencies", W3C_NS)
        if deps is None:
            continue
        for spec in deps.findall("t:spec", W3C_NS):
            val = spec.attrib.get("value", "")
            if val:
                spec_values.append(val)
        for feat in deps.findall("t:feature", W3C_NS):
            fname = feat.attrib.get("value", "")
            satisfied = feat.attrib.get("satisfied", "true")
            if satisfied == "true" and fname in _POST_10_FEATURES:
                return False, f"optional/post-1.0 feature: {fname}"
        for omm in deps.findall("t:on-multiple-match", W3C_NS):
            val = omm.attrib.get("value", "")
            satisfied = omm.attrib.get("satisfied", "true")
            if satisfied == "true" and val == "error":
                return False, "on-multiple-match=error (XSLT 1.0 recovery mode)"

    if not spec_values:
        return True, ""

    unsatisfied: list[str] = []
    for val in spec_values:
        tokens = val.split()
        if not any(tok.startswith("XSLT10") for tok in tokens):
            unsatisfied.append(val)

    if unsatisfied:
        return False, f"requires {', '.join(unsatisfied)}"

    return True, ""


def _parse_string_literal(expr: str) -> str | None:
    """Return the unquoted value of a simple XPath string literal, or None."""
    stripped = expr.strip()
    if len(stripped) >= 2 and stripped[0] == stripped[-1] and stripped[0] in {"'", '"'}:
        inner = stripped[1:-1]
        if stripped[0] not in inner:
            return inner
    return None


def extract_string_params(
    test_case: ET.Element,
    envs: dict[str, ET.Element],
) -> list[tuple[str, str]]:
    """Extract simple string-literal <param> declarations for --stringparam."""
    params: list[tuple[str, str]] = []
    containers: list[ET.Element] = []

    env_el = test_case.find("t:environment", W3C_NS)
    if env_el is not None:
        if "ref" in env_el.attrib:
            ref_el = envs.get(env_el.attrib["ref"])
            if ref_el is not None:
                containers.append(ref_el)
        containers.append(env_el)

    test_el = test_case.find("t:test", W3C_NS)
    if test_el is not None:
        containers.append(test_el)

    for container in containers:
        for p in container.findall("t:param", W3C_NS):
            name = p.attrib.get("name", "").strip()
            select = p.attrib.get("select", "")
            if not name or not select:
                continue
            literal = _parse_string_literal(select)
            if literal is not None:
                params.append((name, literal))
    return params


def resolve_environment(
    test_case: ET.Element,
    envs: dict[str, ET.Element],
    test_set_dir: Path,
) -> tuple[Path | None, bool]:
    """Return (xml_path, is_temp_file) for a test case's primary source."""
    env_el = test_case.find("t:environment", W3C_NS)
    if env_el is None:
        return None, False
    if "ref" in env_el.attrib:
        env_el = envs.get(env_el.attrib["ref"])
        if env_el is None:
            return None, False

    for src in env_el.findall("t:source", W3C_NS):
        if src.attrib.get("role", ".") != ".":
            continue
        if "file" in src.attrib:
            return test_set_dir / src.attrib["file"], False
        content_el = src.find("t:content", W3C_NS)
        if content_el is not None and content_el.text:
            tmp = tempfile.NamedTemporaryFile(
                mode="w", suffix=".xml", delete=False, encoding="utf-8"
            )
            tmp.write(content_el.text)
            tmp.close()
            return Path(tmp.name), True
    return None, False


def run_w3c_suite(
    suite_dir: Path,
    engine_bin: Path,
    limit: int | None,
    timeout_s: float,
) -> dict:
    catalog_path = suite_dir / "catalog.xml"
    if not catalog_path.exists():
        raise FileNotFoundError(f"W3C catalog not found at {catalog_path}")

    tree = ET.parse(catalog_path)
    root = tree.getroot()

    totals = {"applicable": 0, "passed": 0, "failed": 0, "skipped": 0}
    categories: dict[str, dict[str, int]] = defaultdict(
        lambda: {"applicable": 0, "passed": 0, "failed": 0, "skipped": 0}
    )
    skip_reasons: dict[str, int] = defaultdict(int)
    sample_failures: list[dict[str, str]] = []
    sf_map: dict[str, list[dict[str, str]]] = defaultdict(list)
    rc: dict[str, int] = defaultdict(int)

    executed = 0
    for ts_ref in root.findall("t:test-set", W3C_NS):
        rel_file = ts_ref.attrib.get("file", "")
        ts_path = suite_dir / rel_file
        if not ts_path.exists():
            continue

        parts = Path(rel_file).parts
        category = parts[1] if len(parts) >= 2 and parts[0] == "tests" else "misc"
        ts_name = ts_ref.attrib.get("name", ts_path.stem)
        ts_key = f"{category}/{ts_name}"

        try:
            ts_root = ET.parse(ts_path).getroot()
        except ET.ParseError:
            continue

        envs = {
            e.attrib["name"]: e
            for e in ts_root.findall("t:environment", W3C_NS)
            if "name" in e.attrib
        }

        for tc in ts_root.findall("t:test-case", W3C_NS):
            applicable, reason = is_xslt10_applicable(tc, ts_root)
            if not applicable:
                totals["skipped"] += 1
                categories[category]["skipped"] += 1
                skip_reasons[reason] += 1
                continue

            if limit is not None and executed >= limit:
                break

            test_el = tc.find("t:test", W3C_NS)
            ss_el = test_el.find("t:stylesheet", W3C_NS) if test_el is not None else None
            if ss_el is None or "file" not in ss_el.attrib:
                totals["skipped"] += 1
                categories[category]["skipped"] += 1
                skip_reasons["no stylesheet file"] += 1
                continue

            xsl_path = ts_path.parent / ss_el.attrib["file"]
            ver_skip = _stylesheet_version_skip(xsl_path, ts_name)
            if ver_skip is not None:
                totals["skipped"] += 1
                categories[category]["skipped"] += 1
                skip_reasons[ver_skip] += 1
                continue
            xml_path, is_tmp = resolve_environment(tc, envs, ts_path.parent)
            if xml_path is None or not xml_path.exists():
                totals["skipped"] += 1
                categories[category]["skipped"] += 1
                skip_reasons["no primary XML source"] += 1
                continue

            totals["applicable"] += 1
            categories[category]["applicable"] += 1
            executed += 1

            tc_name = tc.attrib.get("name", "unnamed")
            result_el = tc.find("t:result", W3C_NS)

            cmd = [str(engine_bin), "--allow-external-resources"]
            for pname, pval in extract_string_params(tc, envs):
                cmd.extend(["--stringparam", pname, pval])
            cmd.extend([str(xsl_path), str(xml_path)])

            try:
                proc = subprocess.run(
                    cmd,
                    capture_output=True,
                    text=True,
                    timeout=timeout_s,
                    check=False,
                )
                passed, failure_reason = evaluate_result(
                    result_el,
                    proc.returncode,
                    proc.stdout,
                    proc.stderr,
                    ts_path.parent,
                )

                if passed:
                    totals["passed"] += 1
                    categories[category]["passed"] += 1
                else:
                    totals["failed"] += 1
                    categories[category]["failed"] += 1
                    nr = (failure_reason or "output mismatch")[:160]
                    rc[nr] += 1
                    sf_map[ts_key].append({"test": tc_name, "reason": nr})
                    if len(sample_failures) < 50:
                        sample_failures.append({"test": tc_name, "category": category, "test_set": ts_name, "reason": nr})
            except subprocess.TimeoutExpired:
                totals["failed"] += 1
                categories[category]["failed"] += 1
                rc["timeout"] += 1
                sf_map[ts_key].append({"test": tc_name, "reason": "timeout"})
                if len(sample_failures) < 50:
                    sample_failures.append({"test": tc_name, "category": category, "test_set": ts_name, "reason": "timeout"})
            finally:
                if is_tmp and xml_path.exists():
                    xml_path.unlink(missing_ok=True)

        if limit is not None and executed >= limit:
            break

    pass_rate = (
        round((totals["passed"] / totals["applicable"]) * 100.0, 2)
        if totals["applicable"] > 0
        else 0.0
    )

    return {
        "suite": "W3C XSLT Test Collection (XSLT 1.0 applicable subset)",
        "suite_url": "https://github.com/w3c/xslt30-test",
        "generated_at": dt.datetime.now(dt.timezone.utc).isoformat(),
        "pass_rate_pct": pass_rate,
        "totals": totals,
        "categories": dict(sorted(categories.items())),
        "skip_reasons": dict(sorted(skip_reasons.items(), key=lambda kv: -kv[1])[:10]),
        "sample_failures": sample_failures,
        "failure_clusters": {
            "by_test_set": [{"test_set": k, "count": len(v), "sample_tests": [x["test"] for x in v[:5]], "top_reason": max({x["reason"] for x in v}, key=lambda m: sum(1 for x in v if x["reason"] == m))} for k, v in sorted(sf_map.items(), key=lambda kv: (-len(kv[1]), kv[0]))[:40]],
            "by_reason": [{"reason": k, "count": v} for k, v in sorted(rc.items(), key=lambda kv: (-kv[1], kv[0]))[:30]],
        },
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Run XSLT 1.0 conformance tests.")
    parser.add_argument("--suite-dir", type=Path, required=True, help="Path to cloned w3c/xslt30-test")
    parser.add_argument("--engine", type=Path, required=True, help="Path to jits-xslt binary")
    parser.add_argument("--out", type=Path, required=True, help="Output JSON report path")
    parser.add_argument("--limit", type=int, default=None, help="Optional cap on executed tests")
    parser.add_argument("--timeout", type=float, default=5.0, help="Per-test timeout in seconds")
    args = parser.parse_args()

    report = run_w3c_suite(args.suite_dir, args.engine, args.limit, args.timeout)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")

    t = report["totals"]
    print(
        f"Conformance: {report['pass_rate_pct']:.2f}% "
        f"({t['passed']}/{t['applicable']} applicable passed, {t['skipped']} skipped)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
