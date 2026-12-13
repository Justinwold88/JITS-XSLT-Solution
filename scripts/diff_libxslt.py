#!/usr/bin/env python3
"""Differential test harness comparing jits-xslt against libxslt (xsltproc)."""

from __future__ import annotations

import argparse
import datetime as dt
import difflib
import json
import shutil
import subprocess
import sys
from pathlib import Path


def discover_pairs(root_dir: Path) -> list[tuple[Path, Path]]:
    pairs: list[tuple[Path, Path]] = []
    for xsl in sorted(root_dir.rglob("*.xsl")):
        xml = xsl.with_suffix(".xml")
        if xml.exists():
            pairs.append((xsl, xml))
    return pairs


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
    matched = 0
    mismatched = 0

    for xsl, xml in pairs:
        rel = str(xsl.relative_to(corpus_dir))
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
        same_out = ref.stdout.strip() == cand.stdout.strip()
        is_match = same_exit and (ref.returncode != 0 or same_out)

        if is_match:
            matched += 1
            results.append({"case": rel, "status": "match"})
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
    parity_pct = round((matched / total) * 100.0, 2) if total > 0 else 0.0
    return {
        "generated_at": dt.datetime.now(dt.timezone.utc).isoformat(),
        "corpus_dir": str(corpus_dir),
        "total": total,
        "matched": matched,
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
        f"({report['matched']}/{report['total']} matched)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
