#!/usr/bin/env python3
"""Differential test harness comparing jits-xslt against libxslt (xsltproc).

Compares exit status and serialized output for every ``*.xsl`` / ``*.xml`` pair
under ``--corpus-dir``. Because XSLT 1.0 §16 leaves XML declaration encoding
attributes and ``indent="yes"`` inter-element whitespace implementation-defined,
non-exact matches are evaluated with strict, method-aware canonicalization:

* ``method="text"``: exact comparison only.
* ``method="xml"`` (default): XML Canonicalization (C14N, ``strip_text=False``)
  after stripping only a leading UTF-8 BOM and optional ``<?xml ...?>`` prolog.
* ``method="html"`` (explicit or ``<html>`` root): HTML token-stream comparison
  that normalizes tag/attribute case, attribute order, void-element closing,
  equivalent HTML charset ``<meta>`` forms (HTML5 ``<meta charset="...">`` vs.
  XSLT 1.0 §16.2 ``<meta http-equiv="Content-Type" content="text/html; charset=...">``),
  and inter-element newline indentation outside ``<pre>``/``<script>``/``<style>``/
  ``<textarea>`` while preserving all element structure, attributes, and text.
"""

from __future__ import annotations

import argparse
import datetime as dt
import difflib
import json
import re
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET
from html.parser import HTMLParser
from pathlib import Path

XSLT_NS = "http://www.w3.org/1999/XSL/Transform"
_XML_DECL_RE = re.compile(r"^\s*<\?xml\b[^?]*\?>\s*")
_META_CONTENT_TYPE_RE = re.compile(
    r"^\s*text/html\s*;\s*charset\s*=\s*([^\s;]+)\s*$",
    re.IGNORECASE,
)
_WRAPPER_OPEN = "<_jits_c14n_root_>"
_WRAPPER_CLOSE = "</_jits_c14n_root_>"

_HTML_VOID_ELEMENTS = frozenset(
    {
        "area",
        "base",
        "br",
        "col",
        "embed",
        "hr",
        "img",
        "input",
        "link",
        "meta",
        "param",
        "source",
        "track",
        "wbr",
    }
)
_HTML_RAW_WHITESPACE_ELEMENTS = frozenset({"pre", "script", "style", "textarea"})


def discover_pairs(root_dir: Path) -> list[tuple[Path, Path]]:
    pairs: list[tuple[Path, Path]] = []
    for xsl in sorted(root_dir.rglob("*.xsl")):
        xml = xsl.with_suffix(".xml")
        if xml.exists():
            pairs.append((xsl, xml))
    return pairs


def detect_output_method(xsl_path: Path) -> str | None:
    """Read ``<xsl:output method="...">`` from a stylesheet if explicitly declared."""
    try:
        tree = ET.parse(xsl_path)
    except (ET.ParseError, OSError):
        return None

    root = tree.getroot()
    method: str | None = None
    for child in root:
        if child.tag == f"{{{XSLT_NS}}}output":
            declared = child.attrib.get("method")
            if declared:
                method = declared.strip().lower()
    return method


def canonicalize_xml(text: str) -> str | None:
    """Canonicalize an XML document or well-balanced fragment via C14N (strip_text=False)."""
    cleaned = _XML_DECL_RE.sub("", text.lstrip("\ufeff"), count=1).strip()
    if not cleaned:
        return ""

    wrapped = f"{_WRAPPER_OPEN}{cleaned}{_WRAPPER_CLOSE}"
    try:
        c14n = ET.canonicalize(wrapped, strip_text=False)
        if c14n.startswith(_WRAPPER_OPEN) and c14n.endswith(_WRAPPER_CLOSE):
            return c14n[len(_WRAPPER_OPEN) : -len(_WRAPPER_CLOSE)]
        return c14n
    except ET.ParseError:
        pass

    try:
        return ET.canonicalize(cleaned, strip_text=False)
    except ET.ParseError:
        return None


def _normalize_html_attrs(name: str, attrs: list[tuple[str, str | None]]) -> tuple[tuple[str, str], ...]:
    """Normalize HTML element attributes, unifying equivalent charset <meta> forms."""
    norm = tuple(sorted((k.lower(), "" if v is None else v) for k, v in attrs))
    if name != "meta":
        return norm

    # Newer libxslt releases emit HTML5 `<meta charset="UTF-8">`, whereas
    # XSLT 1.0 §16.2 specifies `<meta http-equiv="Content-Type" content="text/html; charset=UTF-8">`.
    attr_map = dict(norm)
    if len(attr_map) == 1 and "charset" in attr_map:
        return (("charset", attr_map["charset"].strip().lower()),)
    if (
        len(attr_map) == 2
        and attr_map.get("http-equiv", "").strip().lower() == "content-type"
        and "content" in attr_map
    ):
        match = _META_CONTENT_TYPE_RE.match(attr_map["content"])
        if match:
            return (("charset", match.group(1).strip().lower()),)
    return norm


class _CanonicalHtmlParser(HTMLParser):
    """Canonical HTML token-stream extractor for XSLT 1.0 §16.2 comparison."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.tokens: list[tuple] = []
        self._raw_ws_depth = 0

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        name = tag.lower()
        norm_attrs = _normalize_html_attrs(name, attrs)
        self.tokens.append(("start", name, norm_attrs))
        if name in _HTML_RAW_WHITESPACE_ELEMENTS:
            self._raw_ws_depth += 1

    def handle_startendtag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        name = tag.lower()
        norm_attrs = _normalize_html_attrs(name, attrs)
        self.tokens.append(("start", name, norm_attrs))
        if name not in _HTML_VOID_ELEMENTS:
            self.tokens.append(("end", name))

    def handle_endtag(self, tag: str) -> None:
        name = tag.lower()
        if name in _HTML_VOID_ELEMENTS:
            return
        if name in _HTML_RAW_WHITESPACE_ELEMENTS and self._raw_ws_depth > 0:
            self._raw_ws_depth -= 1
        self.tokens.append(("end", name))

    def handle_data(self, data: str) -> None:
        if not data:
            return
        if self._raw_ws_depth == 0 and data.strip() == "" and ("\n" in data or "\r" in data):
            return
        self.tokens.append(("text", data))

    def handle_comment(self, data: str) -> None:
        self.tokens.append(("comment", data))

    def handle_pi(self, data: str) -> None:
        self.tokens.append(("pi", data))


def canonicalize_html(text: str) -> list[tuple] | None:
    """Canonicalize HTML output into a normalized event stream."""
    cleaned = text.lstrip("\ufeff").strip()
    if not cleaned:
        return []
    parser = _CanonicalHtmlParser()
    parser.feed(cleaned)
    parser.close()
    # Require at least one HTML tag so arbitrary plain text is not misclassified.
    if not any(tok[0] == "start" for tok in parser.tokens):
        return None
    return parser.tokens


def compare_outputs(ref_out: str, cand_out: str, output_method: str | None) -> str | None:
    """Return match kind ('exact', 'canonical-xml', 'canonical-html') or None on mismatch."""
    if ref_out.strip() == cand_out.strip():
        return "exact"

    if output_method == "text":
        return None

    if output_method != "html":
        ref_xml = canonicalize_xml(ref_out)
        cand_xml = canonicalize_xml(cand_out)
        if ref_xml is not None and cand_xml is not None and ref_xml == cand_xml:
            return "canonical-xml"

    is_html = output_method == "html" or (
        output_method is None and ref_out.lstrip().lower().startswith("<html")
    )
    if is_html:
        ref_html = canonicalize_html(ref_out)
        cand_html = canonicalize_html(cand_out)
        if ref_html is not None and cand_html is not None and ref_html == cand_html:
            return "canonical-html"

    return None


def run_diff(
    corpus_dir: Path,
    engine_bin: Path,
    xsltproc_bin: str,
    timeout_s: float,
) -> dict:
    if shutil.which(xsltproc_bin) is None:
        raise FileNotFoundError(
            f"'{xsltproc_bin}' not found on PATH. Install libxslt (e.g. sudo apt install xsltproc)."
        )

    pairs = discover_pairs(corpus_dir)
    results: list[dict] = []
    exact_matched = 0
    canonical_matched = 0
    mismatched = 0

    for xsl, xml in pairs:
        rel = str(xsl.relative_to(corpus_dir))
        output_method = detect_output_method(xsl)
        ref = subprocess.run(
            [xsltproc_bin, str(xsl), str(xml)],
            capture_output=True,
            text=True,
            timeout=timeout_s,
            check=False,
        )
        cand = subprocess.run(
            [str(engine_bin), str(xsl), str(xml)],
            capture_output=True,
            text=True,
            timeout=timeout_s,
            check=False,
        )

        same_exit = (ref.returncode == 0) == (cand.returncode == 0)
        if not same_exit:
            match_kind = None
        elif ref.returncode != 0:
            match_kind = "exact"
        else:
            match_kind = compare_outputs(ref.stdout, cand.stdout, output_method)

        if match_kind is not None:
            if match_kind == "exact":
                exact_matched += 1
            else:
                canonical_matched += 1
            results.append({"case": rel, "status": "match", "match_kind": match_kind})
        else:
            mismatched += 1
            diff_lines = list(
                difflib.unified_diff(
                    ref.stdout.splitlines(),
                    cand.stdout.splitlines(),
                    fromfile="xsltproc",
                    tofile="jits-xslt",
                    lineterm="",
                )
            )
            results.append(
                {
                    "case": rel,
                    "status": "diff",
                    "xsltproc_exit": ref.returncode,
                    "jits_xslt_exit": cand.returncode,
                    "jits_xslt_stderr": cand.stderr.strip()[:200],
                    "diff_preview": "\n".join(diff_lines[:20]),
                }
            )

    total = len(pairs)
    matched = exact_matched + canonical_matched
    parity_pct = round((matched / total) * 100.0, 2) if total > 0 else 0.0
    return {
        "generated_at": dt.datetime.now(dt.timezone.utc).isoformat(),
        "corpus_dir": str(corpus_dir),
        "total": total,
        "matched": matched,
        "exact_matched": exact_matched,
        "canonical_matched": canonical_matched,
        "mismatched": mismatched,
        "parity_pct": parity_pct,
        "cases": results,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Diff jits-xslt output against xsltproc.")
    parser.add_argument("--corpus-dir", type=Path, required=True)
    parser.add_argument("--engine", type=Path, required=True)
    parser.add_argument("--xsltproc", default="xsltproc")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--timeout", type=float, default=5.0)
    args = parser.parse_args()

    report = run_diff(args.corpus_dir, args.engine, args.xsltproc, args.timeout)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(
        f"Differential vs xsltproc: {report['parity_pct']:.2f}% "
        f"({report['matched']}/{report['total']} matched: "
        f"{report['exact_matched']} exact, {report['canonical_matched']} canonical)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
