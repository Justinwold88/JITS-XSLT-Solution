<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="xml" indent="no"/>
  <xsl:template match="/greeting">
    <result><xsl:value-of select="target"/></result>
  </xsl:template>
</xsl:stylesheet>
