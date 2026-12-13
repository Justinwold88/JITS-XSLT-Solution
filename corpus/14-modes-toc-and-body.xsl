<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html" indent="yes"/>
  <xsl:template match="/book">
    <div>
      <nav><ul><xsl:apply-templates select="chapter" mode="toc"/></ul></nav>
      <xsl:apply-templates select="chapter" mode="body"/>
    </div>
  </xsl:template>
  <xsl:template match="chapter" mode="toc">
    <li><a href="#{@id}"><xsl:value-of select="title"/></a></li>
  </xsl:template>
  <xsl:template match="chapter" mode="body">
    <section id="{@id}"><h2><xsl:value-of select="title"/></h2><p><xsl:value-of select="p"/></p></section>
  </xsl:template>
</xsl:stylesheet>
