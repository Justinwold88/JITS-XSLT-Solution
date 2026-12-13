<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html" indent="yes"/>
  <xsl:attribute-set name="badge">
    <xsl:attribute name="role">status</xsl:attribute>
  </xsl:attribute-set>
  <xsl:template match="/alerts">
    <ul>
      <xsl:for-each select="alert">
        <xsl:element name="li" use-attribute-sets="badge">
          <xsl:attribute name="class">
            <xsl:choose>
              <xsl:when test="@level = 'high'">danger</xsl:when>
              <xsl:otherwise>info</xsl:otherwise>
            </xsl:choose>
          </xsl:attribute>
          <xsl:value-of select="."/>
        </xsl:element>
      </xsl:for-each>
    </ul>
  </xsl:template>
</xsl:stylesheet>
