# `jits-xslt scan` — Static XML/XSLT Security Scanner (SARIF)

`jits-xslt scan` statically audits XML, XSLT, XSD, SVG, RSS, Atom, and OPML files for common XML/XSLT security hazards and outputs either human-readable diagnostics or **SARIF 2.1.0** for GitHub Code Scanning.

## Rules

| Rule ID | Severity | CWE | Detects |
| :--- | :--- | :--- | :--- |
| `JITS-SEC-001` | `error` | CWE-611 | External DTD subsets (`<!DOCTYPE ... SYSTEM/PUBLIC>`) and external entities (`<!ENTITY ... SYSTEM/PUBLIC>`) — XXE risk |
| `JITS-SEC-002` | `error` | CWE-776 | Nested internal DTD entity references — Billion Laughs / DoS amplification risk |
| `JITS-SEC-003` | `warning` | CWE-611 | `<xsl:include>`, `<xsl:import>`, and non-empty `document()` calls that may fetch external resources |
| `JITS-SEC-004` | `warning` | CWE-79 | `disable-output-escaping="yes"` bypassing XML/HTML escaping — XSS risk |
| `JITS-SEC-005` | `error` | CWE-94 | Legacy XSLT script/side-effect extensions (`msxsl:script`, Xalan/Saxon Java extensions, `exsl:document`, `redirect:write`) |
| `JITS-SEC-006` | `note` | CWE-20 | Malformed or hostile XML rejected by `XmlRsParser::with_secure_defaults()` |

## Local Usage

```bash
# Human-readable report (fails on errors by default)
jits-xslt scan corpus/

# Generate SARIF 2.1.0 without failing the step
jits-xslt scan --format sarif --fail-on none -o results.sarif .
```

## GitHub Actions Usage (SARIF Upload)

```yaml
name: XML/XSLT Security Scan
on: [push, pull_request]

permissions:
  contents: read
  security-events: write

jobs:
  xml-security:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: dtolnay/rust-toolchain@stable
      - uses: Justinwold88/JITS-XSLT-Solution/.github/actions/jits-xslt-scan@main
        with:
          paths: "."
          sarif-file: "jits-xslt-scan.sarif"
          fail-on: "none"
      - uses: github/codeql-action/upload-sarif@v3
        with:
          sarif_file: jits-xslt-scan.sarif
```
