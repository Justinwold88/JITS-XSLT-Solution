<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="xml" indent="yes"/>
  <xsl:key name="books-by-cat" match="book" use="@category"/>
  <xsl:template match="/catalog">
    <grouped>
      <xsl:for-each select="book[count(. | key('books-by-cat', @category)[1]) = 1]">
        <xsl:sort select="@category"/>
        <group name="{@category}">
          <xsl:for-each select="key('books-by-cat', @category)">
            <xsl:sort select="title"/>
            <item><xsl:value-of select="title"/></item>
          </xsl:for-each>
        </group>
      </xsl:for-each>
    </grouped>
  </xsl:template>
</xsl:stylesheet>
