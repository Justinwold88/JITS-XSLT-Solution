<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html" indent="yes"/>
  <xsl:template match="/opml">
    <section>
      <h1><xsl:value-of select="head/title"/></h1>
      <ul><xsl:apply-templates select="body/outline"/></ul>
    </section>
  </xsl:template>
  <xsl:template match="outline[@xmlUrl]">
    <li><a href="{@xmlUrl}"><xsl:value-of select="@text"/></a></li>
  </xsl:template>
  <xsl:template match="outline[not(@xmlUrl)]">
    <li><xsl:value-of select="@text"/><ul><xsl:apply-templates select="outline"/></ul></li>
  </xsl:template>
</xsl:stylesheet>
