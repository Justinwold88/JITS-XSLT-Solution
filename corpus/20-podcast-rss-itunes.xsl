<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0"
  xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"
  exclude-result-prefixes="itunes">
  <xsl:output method="html" indent="yes"/>
  <xsl:template match="/rss/channel">
    <section>
      <h1><xsl:value-of select="title"/></h1>
      <xsl:for-each select="item">
        <div>
          <strong><xsl:value-of select="title"/></strong>
          <span> [<xsl:value-of select="itunes:duration"/>] </span>
          <a href="{enclosure/@url}">Listen</a>
        </div>
      </xsl:for-each>
    </section>
  </xsl:template>
</xsl:stylesheet>
