#include <assert.h>
#include <stdio.h>
#include <string.h>

#include "jits_xslt.h"

static const char *SAMPLE_XSL =
    "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>"
    "  <xsl:output method='html' indent='no'/>"
    "  <xsl:param name=\"greeting\" select=\"'Hello'\"/>"
    "  <xsl:template match='/doc'>"
    "    <h1><xsl:value-of select='$greeting'/>, <xsl:value-of select='name'/>!</h1>"
    "  </xsl:template>"
    "</xsl:stylesheet>";

static const char *SAMPLE_XML = "<doc><name>C-API</name></doc>";

int main(void) {
    /* 1. Version check */
    const char *ver = jits_xslt_version();
    assert(ver != NULL && strlen(ver) > 0);

    /* 2. One-shot transform */
    char *out = NULL;
    size_t out_len = 0;
    int rc = jits_xslt_transform(SAMPLE_XSL, 0, SAMPLE_XML, 0, &out, &out_len);
    assert(rc == JITS_XSLT_OK);
    assert(out != NULL);
    assert(strstr(out, "<h1>Hello, C-API!</h1>") != NULL);
    assert(out_len == strlen(out));
    jits_xslt_free_string(out);

    /* 3. Compiled stylesheet + libxslt-style NULL-terminated params */
    JitsXsltStylesheet *sheet = jits_xslt_parse_stylesheet(SAMPLE_XSL, 0, NULL);
    assert(sheet != NULL);
    const char *method = jits_xslt_stylesheet_output_method(sheet);
    assert(method != NULL && strcmp(method, "html") == 0);

    const char *params[] = {"greeting", "Welcome", NULL};
    out = NULL;
    out_len = 0;
    rc = jits_xslt_apply_stylesheet(sheet, SAMPLE_XML, 0, params, &out, &out_len);
    assert(rc == JITS_XSLT_OK);
    assert(out != NULL);
    assert(strstr(out, "<h1>Welcome, C-API!</h1>") != NULL);
    jits_xslt_free_string(out);
    jits_xslt_free_stylesheet(sheet);

    /* 4. Security limits enforced via JitsXsltConfig */
    JitsXsltConfig *cfg = jits_xslt_config_new();
    assert(cfg != NULL);
    jits_xslt_config_set_max_output_bytes(cfg, 4);
    JitsXsltStylesheet *limited = jits_xslt_parse_stylesheet(SAMPLE_XSL, 0, cfg);
    assert(limited != NULL);
    out = NULL;
    rc = jits_xslt_apply_stylesheet(limited, SAMPLE_XML, 0, NULL, &out, NULL);
    assert(rc == JITS_XSLT_ERR_LIMIT);
    assert(out == NULL);
    assert(jits_xslt_last_error() != NULL);
    jits_xslt_free_stylesheet(limited);
    jits_xslt_config_free(cfg);

    /* 5. XXE rejected cleanly */
    const char *xxe =
        "<!DOCTYPE foo [<!ENTITY xxe SYSTEM 'file:///etc/passwd'>]>"
        "<doc><name>&xxe;</name></doc>";
    out = NULL;
    rc = jits_xslt_transform(SAMPLE_XSL, 0, xxe, 0, &out, NULL);
    assert(rc != JITS_XSLT_OK);
    assert(out == NULL);
    assert(jits_xslt_last_error() != NULL);

    printf("All jits_xslt C API tests passed (v%s).\n", ver);
    return 0;
}
