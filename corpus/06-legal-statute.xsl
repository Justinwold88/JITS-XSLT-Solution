<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="text"/>
  <xsl:template match="/act">
    <xsl:value-of select="title"/><xsl:text>&#10;</xsl:text>
    <xsl:apply-templates select="section"/>
  </xsl:template>
  <xsl:template match="section">
    <xsl:text>Section </xsl:text><xsl:number count="section"/><xsl:text>. </xsl:text>
    <xsl:value-of select="heading"/><xsl:text>&#10;</xsl:text>
    <xsl:apply-templates select="clause"/>
  </xsl:template>
  <xsl:template match="clause">
    <xsl:text>  (</xsl:text><xsl:number count="clause" format="a"/><xsl:text>) </xsl:text>
    <xsl:value-of select="."/><xsl:text>&#10;</xsl:text>
  </xsl:template>
</xsl:stylesheet>
