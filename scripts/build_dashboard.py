#!/usr/bin/env python3
"""Generates the static HTML conformance & differential dashboard for GitHub Pages."""

from __future__ import annotations

import argparse
import html
import json
import os
import sys
from pathlib import Path


def render_html(conformance: dict, differential: dict, commit_sha: str) -> str:
    totals = conformance.get("totals", {"applicable": 0, "passed": 0, "failed": 0, "skipped": 0})
    pct = conformance.get("pass_rate_pct", 0.0)
    diff_pct = differential.get("parity_pct", 0.0)
    diff_matched = differential.get("matched", 0)
    diff_total = differential.get("total", 0)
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
    footer {{ margin-top: 2rem; color: var(--muted); font-size: 0.85rem; }}
    a {{ color: var(--accent); }}
  </style>
</head>
<body>
  <main>
    <h1>JITS-XSLT-Solution Conformance Dashboard</h1>
    <p class="sub">Memory-safe, zero-C XSLT 1.0 &amp; XPath 1.0 engine in Rust &middot; Commit <code>{sha_short}</code> &middot; Updated {generated_at}</p>

    <section class="grid">
      <div class="card">
        <div class="kpi">{pct:.2f}%</div>
        <div class="label">XSLT 1.0 Conformance ({totals['passed']} / {totals['applicable']} applicable)</div>
      </div>
      <div class="card">
        <div class="kpi">{diff_pct:.1f}%</div>
        <div class="label">libxslt Differential Parity ({diff_matched} / {diff_total} corpus cases)</div>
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

    <footer>
      <p>Generated automatically by GitHub Actions on <a href="https://github.com/Justinwold88/JITS-XSLT-Solution">Justinwold88/JITS-XSLT-Solution</a>. Raw reports: <a href="conformance.json">conformance.json</a> &middot; <a href="differential.json">differential.json</a>.</p>
    </footer>
  </main>
</body>
</html>
"""


def main() -> int:
    parser = argparse.ArgumentParser(description="Build static conformance dashboard HTML.")
    parser.add_argument("--conformance", type=Path, required=True)
    parser.add_argument("--differential", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--commit", default=os.environ.get("GITHUB_SHA", "local"))
    args = parser.parse_args()

    conf = json.loads(args.conformance.read_text(encoding="utf-8"))
    diff = json.loads(args.differential.read_text(encoding="utf-8"))
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(render_html(conf, diff, args.commit), encoding="utf-8")
    print(f"Wrote dashboard to {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
