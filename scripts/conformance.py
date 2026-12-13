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
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from collections import defaultdict
from pathlib import Path

W3C_NS = {"t": "http://www.w3.org/2012/10/xslt-test-catalog"}


def is_xslt10_applicable(test_case: ET.Element, test_set: ET.Element) -> tuple[bool, str]:
    """Return (applicable, skip_reason) based on W3C catalog <dependencies>."""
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
            if satisfied == "true" and fname in {
                "schema_aware",
                "streaming",
                "higher_order_functions",
                "XSLT_3.0",
            }:
                return False, f"optional/post-1.0 feature: {fname}"

    if not spec_values:
        return True, ""

    # Applicable if any spec tag explicitly includes XSLT10 (e.g., XSLT10 or XSLT10+)
    for val in spec_values:
        tokens = val.split()
        if any(tok.startswith("XSLT10") for tok in tokens):
            return True, ""

    return False, f"requires {', '.join(spec_values)}"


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

    executed = 0
    for ts_ref in root.findall("t:test-set", W3C_NS):
        rel_file = ts_ref.attrib.get("file", "")
        ts_path = suite_dir / rel_file
        if not ts_path.exists():
            continue

        parts = Path(rel_file).parts
        category = parts[1] if len(parts) >= 2 and parts[0] == "tests" else "misc"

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
            expects_error = (
                result_el is not None and result_el.find("t:error", W3C_NS) is not None
            )

            try:
                proc = subprocess.run(
                    [str(engine_bin), str(xsl_path), str(xml_path)],
                    capture_output=True,
                    text=True,
                    timeout=timeout_s,
                    check=False,
                )
                # Phase 1 note: "not yet implemented" is always a failure, even for error tests.
                not_impl = "not yet implemented" in proc.stderr.lower()
                if expects_error:
                    passed = (proc.returncode != 0) and not not_impl
                else:
                    expected_el = (
                        result_el.find("t:assert-xml", W3C_NS)
                        if result_el is not None
                        else None
                    )
                    expected_text = ""
                    if expected_el is not None:
                        if "file" in expected_el.attrib:
                            exp_file = ts_path.parent / expected_el.attrib["file"]
                            expected_text = (
                                exp_file.read_text(encoding="utf-8", errors="replace").strip()
                                if exp_file.exists()
                                else ""
                            )
                        elif expected_el.text:
                            expected_text = expected_el.text.strip()
                    passed = (
                        proc.returncode == 0
                        and bool(expected_text)
                        and proc.stdout.strip() == expected_text
                    )

                if passed:
                    totals["passed"] += 1
                    categories[category]["passed"] += 1
                else:
                    totals["failed"] += 1
                    categories[category]["failed"] += 1
                    if len(sample_failures) < 50:
                        sample_failures.append(
                            {
                                "test": tc_name,
                                "category": category,
                                "reason": (proc.stderr.strip() or "output mismatch")[:160],
                            }
                        )
            except subprocess.TimeoutExpired:
                totals["failed"] += 1
                categories[category]["failed"] += 1
                if len(sample_failures) < 50:
                    sample_failures.append(
                        {"test": tc_name, "category": category, "reason": "timeout"}
                    )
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
