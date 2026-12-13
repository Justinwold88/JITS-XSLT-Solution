<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0"
  xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:dc="http://purl.org/dc/elements/1.1/"
  exclude-result-prefixes="dc">
  <xsl:output method="xml" indent="yes"/>
  <xsl:template match="/record">
    <citation>
      <title><xsl:value-of select="dc:title"/></title>
      <author><xsl:value-of select="dc:creator"/></author>
      <year><xsl:value-of select="substring(dc:date, 1, 4)"/></year>
    </citation>
  </xsl:template>
</xsl:stylesheet>
