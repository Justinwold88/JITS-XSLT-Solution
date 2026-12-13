<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html" indent="yes"/>
  <xsl:template match="/testsuite">
    <div>
      <h1>Suite: <xsl:value-of select="@name"/></h1>
      <p>Passed: <xsl:value-of select="count(testcase[not(failure)])"/> / <xsl:value-of select="count(testcase)"/></p>
      <ul>
        <xsl:for-each select="testcase[failure]">
          <li>FAIL: <xsl:value-of select="@name"/> — <xsl:value-of select="failure/@message"/></li>
        </xsl:for-each>
      </ul>
    </div>
  </xsl:template>
</xsl:stylesheet>
