<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html" indent="yes"/>
  <xsl:template match="/article">
    <main>
      <h1><xsl:value-of select="title"/></h1>
      <xsl:apply-templates select="section"/>
    </main>
  </xsl:template>
  <xsl:template match="section">
    <section>
      <h2><xsl:number count="section" format="1. "/><xsl:value-of select="title"/></h2>
      <xsl:apply-templates select="para|note"/>
    </section>
  </xsl:template>
  <xsl:template match="para"><p><xsl:apply-templates/></p></xsl:template>
  <xsl:template match="note"><aside class="note"><xsl:apply-templates/></aside></xsl:template>
</xsl:stylesheet>
