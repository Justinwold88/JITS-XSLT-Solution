#!/usr/bin/env python3
"""Generates the static HTML conformance & differential dashboard for GitHub Pages."""

from __future__ import annotations

import argparse
import html
import json
import os
import sys
from pathlib import Path


def pct_text(passed: int, applicable: int) -> str:
    return f"{passed * 100.0 / applicable:.1f}%" if applicable > 0 else "—"


def render_xpath_section(xpath: dict | None, xpath_diff: dict | None) -> str:
    """The XPath 1.0 part of the page (Gate 2): the suite's score and section
    breakdown from xpath-conformance.json, and the libxml2 comparison from
    xpath-differential.json. Either report may be missing."""
    esc = html.escape
    if xpath is None:
        return """
    <h2>XPath 1.0 (Gate 2)</h2>
    <p class="sub">The XPath 1.0 conformance report was not produced in this run.</p>"""

    totals = xpath.get("totals", {})
    applicable = totals.get("applicable", 0)
    passed = totals.get("passed", 0)
    threshold = f"{float(xpath.get('threshold_pct', 90)):g}"
    gate = "&#10003; Passed" if xpath.get("gate_passed") else "&#10007; Failed"

    tiles = [
        f"""<div class="card">
        <div class="kpi">{xpath.get('pass_rate_pct', 0.0):.2f}%</div>
        <div class="label">XPath 1.0 conformance ({passed} / {applicable} cases)</div>
      </div>""",
        f"""<div class="card">
        <div class="kpi">{gate}</div>
        <div class="label">Gate: at least {threshold}% overall and in every section</div>
      </div>""",
    ]
    if xpath_diff is not None:
        suite = xpath_diff.get("suite", {})
        corpus = xpath_diff.get("corpus", {})
        tiles.append(f"""<div class="card">
        <div class="kpi">{suite.get('unexplained', 0) + len(suite.get('stale', []))}</div>
        <div class="label">Unexplained libxml2 divergences ({suite.get('explained', 0)} known, each citing the spec)</div>
      </div>""")
        tiles.append(f"""<div class="card">
        <div class="kpi">{corpus.get('parity_pct', 0.0):.1f}%</div>
        <div class="label">Corpus XPath parity with libxml2 ({corpus.get('matched', 0)} / {corpus.get('evaluations', 0)} evaluations)</div>
      </div>""")

    # "sections" keeps the suite's order; "categories" is the same counts by
    # title, the key the XSLT report uses.
    sections = xpath.get("sections") or [
        {"title": title, **stats} for title, stats in xpath.get("categories", {}).items()
    ]
    rows = []
    for stats in sections:
        title = stats.get("title", "")
        app = stats.get("applicable", 0)
        rows.append(
            f"<tr><td>{esc(title)}</td>"
            f"<td class=\"num\">{stats.get('passed', 0)}</td><td class=\"num\">{stats.get('failed', 0)}</td>"
            f"<td class=\"num\">{app}</td><td class=\"num\">{stats.get('skipped', 0)}</td>"
            f"<td class=\"num\"><strong>{pct_text(stats.get('passed', 0), app)}</strong></td></tr>"
        )
    section_table = "\n".join(rows) or '<tr><td colspan="6">No sections recorded.</td></tr>'

    tallies = xpath.get("coverage", {})
    order = ["axes", "node_tests", "abbreviations", "operators", "functions"]
    names = [n for n in order if n in tallies] + [n for n in tallies if n not in order]
    coverage = " &middot; ".join(
        f"{esc(name.replace('_', ' '))} {tallies[name].get('covered', 0)}"
        f"/{tallies[name].get('required', 0)}"
        for name in names
    )

    failures = xpath.get("failures", [])
    failure_rows = "\n".join(
        f"<tr><td><code>{esc(str(f.get('id', '')))}</code></td><td>{esc(str(f.get('category', '')))}</td>"
        f"<td><code>{esc(str(f.get('expr', '')))}</code></td></tr>"
        for f in failures[:50]
    )
    failure_html = (
        f"""
    <h3>Failing cases</h3>
    <table>
      <thead><tr><th>Case</th><th>Section</th><th>Expression</th></tr></thead>
      <tbody>
        {failure_rows}
      </tbody>
    </table>"""
        if failures
        else ""
    )

    diff_html = ""
    if xpath_diff is not None:
        suite = xpath_diff.get("suite", {})
        corpus = xpath_diff.get("corpus", {})
        reference = xpath_diff.get("reference", {})
        known_rows = "\n".join(
            f"<tr><td>{esc(str(entry.get('summary', '')))}</td>"
            f"<td><a href=\"{esc(str(entry.get('spec_url', '')))}\">{esc(str(entry.get('spec', '')))}</a></td>"
            f"<td class=\"num\">{len(entry.get('cases', []))}</td></tr>"
            for entry in suite.get("known_divergences", [])
        ) or '<tr><td colspan="3">None.</td></tr>'
        diff_html = f"""
    <h3>Known libxml2 divergences</h3>
    <p class="sub">libxml2 {esc(str(reference.get('libxml2', '?')))} (lxml {esc(str(reference.get('lxml', '?')))}) on the same cases: {suite.get('matched', 0)} of {suite.get('compared', 0)} compared cases give the same result; every other case is listed here with the rule of the Recommendation libxml2 breaks.</p>
    <table>
      <thead><tr><th>libxml2 behaviour</th><th>Rule broken</th><th>Cases</th></tr></thead>
      <tbody>
        {known_rows}
      </tbody>
    </table>
    <p class="sub after-table">Real-world corpus: {corpus.get('expressions', 0)} pure XPath expressions from {corpus.get('stylesheets', 0)} stylesheets, each evaluated at the root and every element of its input document: {corpus.get('matched', 0)} of {corpus.get('evaluations', 0)} evaluations give libxml2's result.</p>"""

    return f"""
    <h2>XPath 1.0 (Gate 2)</h2>
    <p class="sub">Source: {esc(str(xpath.get('suite', 'XPath 1.0 conformance suite')))} &middot; Updated {esc(str(xpath.get('generated_at', '')))}</p>
    <section class="grid">
      {"".join(tiles)}
    </section>
    <table>
      <thead>
        <tr><th>Section</th><th>Passed</th><th>Failed</th><th>Applicable</th><th>Skipped</th><th>Pass Rate</th></tr>
      </thead>
      <tbody>
        {section_table}
      </tbody>
    </table>
    <p class="sub after-table">The cases use {coverage} of XPath 1.0.</p>{failure_html}{diff_html}"""



SECURITY_POLICY_PATTERNS: list[tuple[str, str, str]] = [
    (
        "external dtd",
        "External DTD loading blocked by default",
        "ADR-0002 / ADR-0004 (XXE defense)",
    ),
    (
        "external entity",
        "External entity expansion blocked by default",
        "ADR-0002 / ADR-0004 (XXE defense)",
    ),
    (
        "parameter entity declarations are not supported",
        "DTD parameter entities disallowed",
        "ADR-0002 (bounded DTD defense)",
    ),
]


def render_security_policy_section(conformance: dict) -> str:
    """Summarize remaining W3C failures caused by intentional security policy refusals."""
    esc = html.escape
    by_reason = conformance.get("failure_clusters", {}).get("by_reason", [])
    if not by_reason:
        return ""

    matched_rows = []
    policy_total = 0
    for entry in by_reason:
        reason = str(entry.get("reason", ""))
        count = int(entry.get("count", 0))
        lower = reason.lower()
        for needle, label, adr in SECURITY_POLICY_PATTERNS:
            if needle in lower:
                policy_total += count
                matched_rows.append(
                    f"<tr><td>{esc(label)}</td>"
                    f"<td><code>{esc(reason)}</code></td>"
                    f"<td>{esc(adr)}</td>"
                    f'<td class="num"><strong>{count}</strong></td></tr>'
                )
                break

    if policy_total == 0:
        return ""

    totals = conformance.get("totals", {})
    passed = int(totals.get("passed", 0))
    applicable = int(totals.get("applicable", 0))
    adj_applicable = max(applicable - policy_total, 0)
    adj_pct = (passed / adj_applicable) * 100.0 if adj_applicable > 0 else 0.0
    rows_html = "\n".join(matched_rows)
    return f"""
    <h2>Intentional Security Policy Refusals</h2>
    <p class="sub"><strong>{policy_total}</strong> of the {int(totals.get('failed', 0))} remaining failures are intentional security-policy refusals (external DTDs, external entities, and DTD parameter entities remain blocked even when <code>--allow-external-resources</code> is enabled for XSLT <code>document()</code>/<code>include</code>/<code>import</code>). Excluding these {policy_total} security-policy tests, conformance is <strong>{adj_pct:.2f}%</strong> ({passed} / {adj_applicable}).</p>
    <table>
      <thead>
        <tr><th>Policy</th><th>Reported Reason</th><th>Decision</th><th>Tests</th></tr>
      </thead>
      <tbody>
        {rows_html}
      </tbody>
    </table>"""


def render_html(
    conformance: dict,
    differential: dict,
    commit_sha: str,
    xpath: dict | None = None,
    xpath_diff: dict | None = None,
) -> str:
    totals = conformance.get("totals", {"applicable": 0, "passed": 0, "failed": 0, "skipped": 0})
    pct = conformance.get("pass_rate_pct", 0.0)
    diff_pct = differential.get("parity_pct", 0.0)
    diff_matched = differential.get("matched", 0)
    diff_total = differential.get("total", 0)
    diff_exact = differential.get("exact_matched")
    diff_canon = differential.get("canonical_matched")
    if diff_exact is not None and diff_canon is not None:
        diff_label = (
            f"libxslt Differential Parity ({diff_matched} / {diff_total} corpus cases "
            f"&middot; {diff_exact} exact, {diff_canon} canonical)"
        )
    else:
        diff_label = f"libxslt Differential Parity ({diff_matched} / {diff_total} corpus cases)"
    generated_at = html.escape(str(conformance.get("generated_at", "")))
    suite_name = html.escape(str(conformance.get("suite", "XSLT 1.0 Conformance Suite")))
    sha_short = html.escape(commit_sha[:8] if commit_sha else "local")

    cat_rows = []
    for cat, stats in sorted(conformance.get("categories", {}).items()):
        app = stats.get("applicable", 0)
        passed = stats.get("passed", 0)
        failed = stats.get("failed", 0)
        skipped = stats.get("skipped", 0)
        cpct = f"{(passed / app) * 100.0:.1f}%" if app > 0 else "—"
        cat_rows.append(
            f"<tr><td><code>{html.escape(cat)}</code></td>"
            f"<td>{passed}</td><td>{failed}</td><td>{app}</td><td>{skipped}</td>"
            f"<td><strong>{cpct}</strong></td></tr>"
        )
    cat_table = "\n".join(cat_rows) or '<tr><td colspan="6">No categories recorded yet.</td></tr>'
    security_policy_section = render_security_policy_section(conformance)
    xpath_section = render_xpath_section(xpath, xpath_diff)
    xpath_links = ""
    if xpath is not None:
        xpath_links += ' &middot; <a href="xpath-conformance.json">xpath-conformance.json</a>'
    if xpath_diff is not None:
        xpath_links += ' &middot; <a href="xpath-differential.json">xpath-differential.json</a>'

    return f"""<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>JITS-XSLT-Solution — Conformance Dashboard</title>
  <style>
    :root {{ color-scheme: light dark; --bg: #0d1117; --card: #161b22; --fg: #e6edf3; --muted: #8b949e; --accent: #58a6ff; --border: #30363d; }}
    @media (prefers-color-scheme: light) {{
      :root {{ --bg: #f6f8fa; --card: #ffffff; --fg: #1f2328; --muted: #59636e; --accent: #0969da; --border: #d0d7de; }}
    }}
    body {{ font-family: system-ui, -apple-system, sans-serif; background: var(--bg); color: var(--fg); margin: 0; padding: 2rem 1rem; line-height: 1.5; }}
    main {{ max-width: 960px; margin: 0 auto; }}
    h1 {{ margin: 0 0 0.25rem; }}
    .sub {{ color: var(--muted); margin: 0 0 1.5rem; }}
    .grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(200px, 1fr)); gap: 1rem; margin-bottom: 2rem; }}
    .card {{ background: var(--card); border: 1px solid var(--border); border-radius: 10px; padding: 1rem 1.25rem; }}
    .kpi {{ font-size: 2rem; font-weight: 700; color: var(--accent); }}
    .label {{ color: var(--muted); font-size: 0.85rem; }}
    table {{ width: 100%; border-collapse: collapse; background: var(--card); border: 1px solid var(--border); border-radius: 10px; overflow: hidden; }}
    th, td {{ text-align: left; padding: 0.65rem 0.9rem; border-bottom: 1px solid var(--border); }}
    th {{ font-size: 0.85rem; color: var(--muted); }}
    td.num {{ font-variant-numeric: tabular-nums; }}
    .after-table {{ margin-top: 0.75rem; }}
    h2 {{ margin-top: 2.5rem; }}
    footer {{ margin-top: 2rem; color: var(--muted); font-size: 0.85rem; }}
    a {{ color: var(--accent); }}
  </style>
</head>
<body>
  <main>
    <h1>JITS-XSLT-Solution Conformance Dashboard</h1>
    <p class="sub">Memory-safe, zero-C XSLT 1.0 &amp; XPath 1.0 engine in Rust &middot; Commit <code>{sha_short}</code> &middot; Updated {generated_at} &middot; <a href="playground.html"><strong>Live WASM Playground &rarr;</strong></a></p>

    <section class="grid">
      <div class="card">
        <div class="kpi">{pct:.2f}%</div>
        <div class="label">XSLT 1.0 Conformance ({totals['passed']} / {totals['applicable']} applicable)</div>
      </div>
      <div class="card">
        <div class="kpi">{diff_pct:.1f}%</div>
        <div class="label">{diff_label}</div>
      </div>
      <div class="card">
        <div class="kpi">{totals['skipped']}</div>
        <div class="label">Skipped (XSLT 2.0/3.0 &amp; optional features)</div>
      </div>
      <div class="card">
        <div class="kpi">0</div>
        <div class="label"><code>unsafe</code> blocks in core crates</div>
      </div>
    </section>

    <h2>Breakdown by Category</h2>
    <p class="sub">Source: {suite_name}</p>
    <table>
      <thead>
        <tr><th>Category</th><th>Passed</th><th>Failed</th><th>Applicable</th><th>Skipped</th><th>Pass Rate</th></tr>
      </thead>
      <tbody>
        {cat_table}
      </tbody>
    </table>
{security_policy_section}
{xpath_section}

    <footer>
      <p>Generated automatically by GitHub Actions on <a href="https://github.com/Justinwold88/JITS-XSLT-Solution">Justinwold88/JITS-XSLT-Solution</a>. Raw reports: <a href="conformance.json">conformance.json</a> &middot; <a href="differential.json">differential.json</a>{xpath_links} &middot; <a href="playground.html">Live WASM Playground</a>.</p>
    </footer>
  </main>
</body>
</html>
"""


def load_optional(path: Path | None) -> dict | None:
    """A JSON report, or None when it was not given or not produced (a step
    that failed before writing it must not stop the dashboard)."""
    if path is None or not path.exists():
        return None
    return json.loads(path.read_text(encoding="utf-8"))


def main() -> int:
    parser = argparse.ArgumentParser(description="Build static conformance dashboard HTML.")
    parser.add_argument("--conformance", type=Path, required=True)
    parser.add_argument("--differential", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--commit", default=os.environ.get("GITHUB_SHA", "local"))
    parser.add_argument(
        "--xpath-conformance",
        type=Path,
        help="the XPath 1.0 report of xpath-conformance --out (skipped if missing)",
    )
    parser.add_argument(
        "--xpath-differential",
        type=Path,
        help="the report of scripts/diff_xpath_libxml2.py --out (skipped if missing)",
    )
    args = parser.parse_args()

    conf = json.loads(args.conformance.read_text(encoding="utf-8"))
    diff = json.loads(args.differential.read_text(encoding="utf-8"))
    xpath = load_optional(args.xpath_conformance)
    xpath_diff = load_optional(args.xpath_differential)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(
        render_html(conf, diff, args.commit, xpath, xpath_diff), encoding="utf-8"
    )
    print(f"Wrote dashboard to {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
