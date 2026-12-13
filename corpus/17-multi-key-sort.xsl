<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="xml" indent="yes"/>
  <xsl:template match="/scores">
    <ranked>
      <xsl:for-each select="entry">
        <xsl:sort select="@team" order="ascending"/>
        <xsl:sort select="@points" data-type="number" order="descending"/>
        <row team="{@team}" points="{@points}"/>
      </xsl:for-each>
    </ranked>
  </xsl:template>
</xsl:stylesheet>
