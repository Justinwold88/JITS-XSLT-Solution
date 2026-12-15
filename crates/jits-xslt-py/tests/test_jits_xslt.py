import pytest

import jits_xslt

SAMPLE_XSL = '''<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html" indent="no"/>
  <xsl:param name="greeting" select="'Hello'"/>
  <xsl:template match="/doc">
    <h1><xsl:value-of select="$greeting"/>, <xsl:value-of select="name"/>!</h1>
  </xsl:template>
</xsl:stylesheet>'''

SAMPLE_XML = "<doc><name>Python</name></doc>"


def test_version():
    assert isinstance(jits_xslt.__version__, str)
    assert len(jits_xslt.__version__) > 0


def test_one_shot_transform_and_params():
    out = jits_xslt.transform(SAMPLE_XSL, SAMPLE_XML)
    assert "<h1>Hello, Python!</h1>" in out

    out_custom = jits_xslt.transform(SAMPLE_XSL, SAMPLE_XML, params={"greeting": "Welcome"})
    assert "<h1>Welcome, Python!</h1>" in out_custom


def test_compiled_stylesheet_reuse_and_output_method():
    sheet = jits_xslt.Stylesheet.compile(SAMPLE_XSL)
    assert sheet.output_method == "html"
    assert "<h1>Hello, Alice!</h1>" in sheet.transform("<doc><name>Alice</name></doc>")
    assert "<h1>Hi, Bob!</h1>" in sheet.transform(
        "<doc><name>Bob</name></doc>", params={"greeting": "Hi"}
    )


def test_transform_to_bytes_returns_bytes():
    raw = jits_xslt.transform_to_bytes(SAMPLE_XSL, SAMPLE_XML)
    assert isinstance(raw, bytes)
    assert b"<h1>Hello, Python!</h1>" in raw


def test_virtual_resources_include_and_document():
    inc_xsl = '''<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:template name="badge">[<xsl:value-of select="document('extra.xml')/meta/tag"/>]</xsl:template>
</xsl:stylesheet>'''
    main_xsl = '''<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="text"/>
  <xsl:include href="inc.xsl"/>
  <xsl:template match="/"><xsl:call-template name="badge"/></xsl:template>
</xsl:stylesheet>'''
    resources = {"inc.xsl": inc_xsl, "extra.xml": "<meta><tag>safe-rust</tag></meta>"}

    # Blocked by default when allow_external_resources is False
    with pytest.raises(jits_xslt.XsltError):
        jits_xslt.transform(main_xsl, "<root/>", resources=resources)

    # Succeeds when explicitly opted in
    out = jits_xslt.transform(
        main_xsl,
        "<root/>",
        allow_external_resources=True,
        resources=resources,
    )
    assert out == "[safe-rust]"


def test_security_limits_and_xxe_rejected():
    with pytest.raises(jits_xslt.XsltError):
        jits_xslt.transform(SAMPLE_XSL, SAMPLE_XML, max_output_bytes=4)

    xxe = '<!DOCTYPE foo [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><doc><name>&xxe;</name></doc>'
    with pytest.raises(jits_xslt.XsltError):
        jits_xslt.transform(SAMPLE_XSL, xxe)


def test_eval_xpath():
    xml = "<items><item id='1'>alpha</item><item id='2'>beta</item></items>"
    assert jits_xslt.eval_xpath("//item[@id='2']", xml) == "beta"
    assert jits_xslt.eval_xpath("count(//item)", xml) == "2"
