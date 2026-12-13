<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0"
  xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:sm="http://www.sitemaps.org/schemas/sitemap/0.9"
  exclude-result-prefixes="sm">
  <xsl:output method="html" indent="yes"/>
  <xsl:template match="/sm:urlset">
    <table>
      <tr><th>URL</th><th>Last Modified</th><th>Priority</th></tr>
      <xsl:for-each select="sm:url">
        <xsl:sort select="sm:priority" data-type="number" order="descending"/>
        <tr>
          <td><a href="{sm:loc}"><xsl:value-of select="sm:loc"/></a></td>
          <td><xsl:value-of select="sm:lastmod"/></td>
          <td><xsl:value-of select="sm:priority"/></td>
        </tr>
      </xsl:for-each>
    </table>
  </xsl:template>
</xsl:stylesheet>
