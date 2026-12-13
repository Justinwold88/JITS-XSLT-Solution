<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="xml" indent="yes"/>
  <xsl:template match="/metrics">
    <svg xmlns="http://www.w3.org/2000/svg" width="300" height="120">
      <xsl:for-each select="phase">
        <rect x="{(position() - 1) * 90 + 10}" y="{100 - @pct}" width="60" height="{@pct}"/>
      </xsl:for-each>
    </svg>
  </xsl:template>
</xsl:stylesheet>
