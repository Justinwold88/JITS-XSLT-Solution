<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="xml" indent="yes"/>
  <xsl:template match="/invoice">
    <summary invoice="{@number}" customer="{customer}">
      <lineCount><xsl:value-of select="count(line)"/></lineCount>
      <total><xsl:value-of select="format-number(sum(line/amount), '#,##0.00')"/></total>
    </summary>
  </xsl:template>
</xsl:stylesheet>
