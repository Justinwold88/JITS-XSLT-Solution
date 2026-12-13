# Real-World XSLT 1.0 Corpus

20 clean-room, MIT/Apache-2.0 XSLT 1.0 stylesheet + XML pairs modeled on production XML workflows (RSS/Atom, Sitemaps, DocBook, TEI, legislative/legal, UBL invoices, JUnit, OPML, SVG, Maven POM, Dublin Core, Muenchian grouping, modes, recursion, and whitespace handling).

Every pair is executed by `scripts/diff_libxslt.py` against `xsltproc` (`libxslt`) in CI to track real-world parity.

| # | Case | Pattern Exercised |
| :--- | :--- | :--- |
| 01 | `01-rss2-feed` | RSS 2.0 feed to HTML reader view |
| 02 | `02-atom-feed` | Atom 1.0 namespaced feed to HTML list |
| 03 | `03-sitemap-xml` | XML Sitemap to human-readable HTML index |
| 04 | `04-docbook-article` | DocBook article with nested sections and callouts |
| 05 | `05-tei-manuscript` | TEI-style scholarly text with inline emphasis and notes |
| 06 | `06-legal-statute` | Legislative / legal document with hierarchical clause numbering |
| 07 | `07-ubl-invoice` | Business invoice calculation with sum() and format-number() |
| 08 | `08-muenchian-grouping` | Muenchian grouping using xsl:key and generate-id() |
| 09 | `09-junit-report` | JUnit XML test report to summary HTML |
| 10 | `10-opml-subscriptions` | OPML feed subscription list to nested HTML outline |
| 11 | `11-svg-bar-chart` | XML metrics to inline SVG bar chart |
| 12 | `12-maven-pom-deps` | Maven POM dependency list to CSV text output |
| 13 | `13-identity-transform-filter` | Classic XSLT 1.0 identity transform stripping sensitive attributes |
| 14 | `14-modes-toc-and-body` | Template modes generating table of contents and body in one pass |
| 15 | `15-recursive-string-replace` | Named recursive template with xsl:with-param for string replacement |
| 16 | `16-dublin-core-metadata` | Dublin Core namespaced bibliographic metadata extraction |
| 17 | `17-multi-key-sort` | Multi-key xsl:sort (string ascending + numeric descending) |
| 18 | `18-whitespace-strip-preserve` | xsl:strip-space and normalize-space() handling |
| 19 | `19-attribute-sets-and-choose` | xsl:attribute-set and xsl:choose/xsl:when conditional styling |
| 20 | `20-podcast-rss-itunes` | Podcast RSS with iTunes namespace and duration formatting |
