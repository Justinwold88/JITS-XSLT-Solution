# `jits-xslt` (Python Bindings)

Memory-safe, zero-C **XSLT 1.0 + XPath 1.0** bindings for Python built with PyO3 on top of `jits-xslt-core`.

## Quickstart (Local Dev)

```bash
python -m venv .venv
source .venv/bin/activate
pip install maturin pytest
maturin develop --manifest-path crates/jits-xslt-py/Cargo.toml
pytest -v crates/jits-xslt-py/tests
```

## Usage

```python
import jits_xslt

xsl = '''<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html" indent="no"/>
  <xsl:param name="title" select="'Report'"/>
  <xsl:template match="/doc"><h1><xsl:value-of select="$title"/>: <xsl:value-of select="."/></h1></xsl:template>
</xsl:stylesheet>'''

sheet = jits_xslt.Stylesheet.compile(xsl)
print(sheet.transform("<doc>Ready</doc>", params={"title": "Status"}))
```

## Security Defaults

- External resources (`xsl:include`, `xsl:import`, `document()`) are **disabled by default** (`allow_external_resources=False`).
- External XXE entities are rejected; internal DTD expansion is strictly bounded.
- Template recursion depth (`max_recursion_depth=256`) and output size (`max_output_bytes=32 MiB`) are bounded by default.
- Releases the Python GIL during stylesheet compilation and transformation.
