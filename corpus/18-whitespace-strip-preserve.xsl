<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="xml" indent="no"/>
  <xsl:strip-space elements="doc"/>
  <xsl:template match="/doc">
    <out>
      <p><xsl:value-of select="normalize-space(p)"/></p>
      <pre><xsl:value-of select="pre"/></pre>
    </out>
  </xsl:template>
</xsl:stylesheet>
