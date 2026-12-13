# Security Policy

Security and memory safety are the primary reasons **JITS-XSLT-Solution** exists.

## Supported Versions

During pre-1.0 development, security fixes are applied directly to `main`. Once `v1.0.0` is released, the latest minor release series will receive security updates.

## Secure-by-Default Design Guarantees

- **Memory safety**: Core crates (`jits-xslt-tree`, `jits-xslt-xpath`, `jits-xslt-core`) enforce `#![forbid(unsafe_code)]`.
- **No external entity expansion (XXE)**: External DTDs and external entities are disabled to prevent XXE and "billion laughs" expansion attacks.
- **External resources disabled by default**: `document()`, `xsl:include`, and `xsl:import` do not access the filesystem or network unless explicitly enabled by the caller via a `ResourceLoader`.
- **Bounded execution**: Input size, node count, recursion depth, and output size limits are enforced by default via `EngineConfig`.

## Reporting a Vulnerability

**Please do not report security vulnerabilities in public GitHub issues.**

Instead, report them privately using **GitHub Private Vulnerability Reporting**:

1. Go to the **Security** tab of `Justinwold88/JITS-XSLT-Solution`.
2. Click **Report a vulnerability**.
3. Include a minimal XML/XSLT reproducer, expected vs. actual behavior (e.g., panic, unbounded memory, hang, or spec bypass), and the commit SHA or version tested.

We will acknowledge reports within 72 hours and coordinate a fix and disclosure timeline with you.

### Upstream `libxslt` Bugs

If differential testing against `libxslt` uncovers a vulnerability in `libxslt` itself, we follow responsible disclosure directly with the GNOME/libxslt security contacts before publishing any write-up.
