<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0"
  xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:atom="http://www.w3.org/2005/Atom"
  exclude-result-prefixes="atom">
  <xsl:output method="html" indent="yes"/>
  <xsl:template match="/atom:feed">
    <section>
      <h1><xsl:value-of select="atom:title"/></h1>
      <xsl:for-each select="atom:entry">
        <article>
          <h2><a href="{atom:link/@href}"><xsl:value-of select="atom:title"/></a></h2>
          <p><xsl:value-of select="atom:summary"/></p>
        </article>
      </xsl:for-each>
    </section>
  </xsl:template>
</xsl:stylesheet>
