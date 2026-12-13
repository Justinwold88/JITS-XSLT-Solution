#!/usr/bin/env python3
"""Static CI guard verifying #![forbid(unsafe_code)] remains enforced on core crates."""

from __future__ import annotations

import sys
from pathlib import Path

REQUIRED_FORBID_FILES = [
    Path("crates/jits-xslt-tree/src/lib.rs"),
    Path("crates/jits-xslt-xpath/src/lib.rs"),
    Path("crates/jits-xslt-core/src/lib.rs"),
    Path("crates/jits-xslt-cli/src/main.rs"),
]


def main() -> int:
    failures: list[str] = []
    for path in REQUIRED_FORBID_FILES:
        if not path.exists():
            failures.append(f"Missing required crate root: {path}")
            continue
        text = path.read_text(encoding="utf-8")
        if "#![forbid(unsafe_code)]" not in text:
            failures.append(f"Missing #![forbid(unsafe_code)] in {path}")

    if failures:
        for msg in failures:
            print(f"SAFETY GUARD FAILED: {msg}", file=sys.stderr)
        return 1

    print(
        f"Safety guard OK: #![forbid(unsafe_code)] verified in {len(REQUIRED_FORBID_FILES)} crates."
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
