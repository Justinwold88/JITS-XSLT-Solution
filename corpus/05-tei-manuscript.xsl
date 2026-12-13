<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html" indent="yes"/>
  <xsl:template match="/TEI">
    <article>
      <h1><xsl:value-of select="teiHeader/fileDesc/titleStmt/title"/></h1>
      <xsl:apply-templates select="text/body/p"/>
    </article>
  </xsl:template>
  <xsl:template match="p"><p><xsl:apply-templates/></p></xsl:template>
  <xsl:template match="date"><time datetime="{@when}"><xsl:apply-templates/></time></xsl:template>
  <xsl:template match="hi[@rend='italic']"><em><xsl:apply-templates/></em></xsl:template>
</xsl:stylesheet>
