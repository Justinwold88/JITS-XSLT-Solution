#!/usr/bin/env python3
"""Speed and WASM binary size benchmark harness for JITS-XSLT-Solution.

Compares native release `jits-xslt` against `xsltproc` (`libxslt`) across the
real-world corpus and reports raw + gzip-9 compressed sizes for any built
`jits_xslt_wasm_bg.wasm` bundle.
"""

from __future__ import annotations

import argparse
import datetime as dt
import gzip
import json
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path


def discover_pairs(corpus_dir: Path) -> list[tuple[Path, Path]]:
    pairs: list[tuple[Path, Path]] = []
    for xsl in sorted(corpus_dir.rglob("*.xsl")):
        xml = xsl.with_suffix(".xml")
        if xml.exists():
            pairs.append((xsl, xml))
    return pairs


def measure_command(cmd: list[str], warmup: int, iterations: int, timeout_s: float) -> list[float]:
    for _ in range(warmup):
        proc = subprocess.run(cmd, capture_output=True, timeout=timeout_s, check=False)
        if proc.returncode != 0:
            raise RuntimeError(
                f"Command failed (exit {proc.returncode}): {' '.join(cmd)}\n"
                f"{proc.stderr.decode('utf-8', errors='replace')[:200]}"
            )

    samples_ms: list[float] = []
    for _ in range(iterations):
        start = time.perf_counter()
        proc = subprocess.run(cmd, capture_output=True, timeout=timeout_s, check=False)
        elapsed_ms = (time.perf_counter() - start) * 1000.0
        if proc.returncode != 0:
            raise RuntimeError(f"Command failed (exit {proc.returncode}): {' '.join(cmd)}")
        samples_ms.append(elapsed_ms)
    return samples_ms


def measure_wasm_size(wasm_path: Path | None) -> dict | None:
    if wasm_path is None or not wasm_path.exists():
        return None
    raw = wasm_path.read_bytes()
    gz = gzip.compress(raw, compresslevel=9)
    return {
        "path": str(wasm_path),
        "raw_bytes": len(raw),
        "raw_kib": round(len(raw) / 1024.0, 2),
        "gzip_bytes": len(gz),
        "gzip_kib": round(len(gz) / 1024.0, 2),
    }


def run_benchmark(
    corpus_dir: Path,
    engine_bin: Path,
    xsltproc_bin: str,
    wasm_path: Path | None,
    warmup: int,
    iterations: int,
    timeout_s: float,
) -> dict:
    has_xsltproc = shutil.which(xsltproc_bin) is not None
    pairs = discover_pairs(corpus_dir)
    if not pairs:
        raise FileNotFoundError(f"No .xsl/.xml pairs found under {corpus_dir}")

    cases: list[dict] = []
    jits_medians: list[float] = []
    xsltproc_medians: list[float] = []

    for xsl, xml in pairs:
        rel = str(xsl.relative_to(corpus_dir))
        jits_samples = measure_command(
            [str(engine_bin), str(xsl), str(xml)], warmup, iterations, timeout_s
        )
        jits_med = statistics.median(jits_samples)
        jits_medians.append(jits_med)

        entry: dict = {
            "case": rel,
            "jits_median_ms": round(jits_med, 3),
            "jits_min_ms": round(min(jits_samples), 3),
        }

        if has_xsltproc:
            ref_samples = measure_command(
                [xsltproc_bin, str(xsl), str(xml)], warmup, iterations, timeout_s
            )
            ref_med = statistics.median(ref_samples)
            xsltproc_medians.append(ref_med)
            entry["xsltproc_median_ms"] = round(ref_med, 3)
            entry["xsltproc_min_ms"] = round(min(ref_samples), 3)
            entry["ratio_vs_xsltproc"] = round(jits_med / ref_med, 2) if ref_med > 0 else None

        cases.append(entry)

    total_jits_ms = round(sum(jits_medians), 2)
    total_xsltproc_ms = round(sum(xsltproc_medians), 2) if xsltproc_medians else None
    overall_ratio = (
        round(total_jits_ms / total_xsltproc_ms, 2)
        if total_xsltproc_ms and total_xsltproc_ms > 0
        else None
    )

    return {
        "generated_at": dt.datetime.now(dt.timezone.utc).isoformat(),
        "corpus_dir": str(corpus_dir),
        "iterations": iterations,
        "warmup": warmup,
        "summary": {
            "cases": len(cases),
            "jits_total_median_ms": total_jits_ms,
            "xsltproc_total_median_ms": total_xsltproc_ms,
            "overall_ratio_vs_xsltproc": overall_ratio,
        },
        "wasm_size": measure_wasm_size(wasm_path),
        "cases": cases,
    }


def print_markdown_summary(report: dict) -> None:
    s = report["summary"]
    print(f"\nBenchmark ({s['cases']} corpus cases, {report['iterations']} iterations each):")
    if s["xsltproc_total_median_ms"] is not None:
        print(
            f"  Total median time: jits-xslt {s['jits_total_median_ms']:.2f} ms vs "
            f"xsltproc {s['xsltproc_total_median_ms']:.2f} ms "
            f"({s['overall_ratio_vs_xsltproc']}x)"
        )
    else:
        print(f"  Total median time: jits-xslt {s['jits_total_median_ms']:.2f} ms (xsltproc not found)")

    ws = report.get("wasm_size")
    if ws:
        print(
            f"  WASM size ({ws['path']}): {ws['raw_kib']:.1f} KiB raw | "
            f"{ws['gzip_kib']:.1f} KiB gzip-9"
        )


def main() -> int:
    parser = argparse.ArgumentParser(description="Benchmark jits-xslt vs xsltproc and measure WASM size.")
    parser.add_argument("--corpus-dir", type=Path, default=Path("corpus"))
    parser.add_argument("--engine", type=Path, default=Path("target/release/jits-xslt"))
    parser.add_argument("--xsltproc", default="xsltproc")
    parser.add_argument(
        "--wasm",
        type=Path,
        default=Path("extensions/chromium/wasm/jits_xslt_wasm_bg.wasm"),
    )
    parser.add_argument("--warmup", type=int, default=1)
    parser.add_argument("--iterations", type=int, default=5)
    parser.add_argument("--timeout", type=float, default=10.0)
    parser.add_argument("--out", type=Path, default=None)
    args = parser.parse_args()

    report = run_benchmark(
        args.corpus_dir,
        args.engine,
        args.xsltproc,
        args.wasm,
        args.warmup,
        args.iterations,
        args.timeout,
    )
    print_markdown_summary(report)
    if args.out is not None:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print(f"  Wrote JSON report to {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
