#ifndef JITS_XSLT_H
#define JITS_XSLT_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Status codes returned by jits_xslt_* functions. */
#define JITS_XSLT_OK 0
#define JITS_XSLT_ERR_NULL_PTR 1
#define JITS_XSLT_ERR_INVALID_UTF8 2
#define JITS_XSLT_ERR_COMPILE 3
#define JITS_XSLT_ERR_TRANSFORM 4
#define JITS_XSLT_ERR_LIMIT 5
#define JITS_XSLT_ERR_EXTERNAL_DISABLED 6
#define JITS_XSLT_ERR_PANIC 99

/* Opaque handle for engine configuration (EngineConfig). */
typedef struct JitsXsltConfig JitsXsltConfig;

/* Opaque handle for a compiled XSLT 1.0 stylesheet. */
typedef struct JitsXsltStylesheet JitsXsltStylesheet;

/* Returns a static NUL-terminated version string (e.g. "0.1.0"). */
const char *jits_xslt_version(void);

/* Returns the last thread-local error message, or NULL if no error occurred. */
const char *jits_xslt_last_error(void);

/* Clears the thread-local error message. */
void jits_xslt_clear_error(void);

/* Creates a new configuration with secure defaults (external resources disabled). */
JitsXsltConfig *jits_xslt_config_new(void);

/* Enables (non-zero) or disables (0) external resource loading. */
void jits_xslt_config_set_allow_external(JitsXsltConfig *cfg, int allow);

/* Sets the maximum serialized output size in bytes. */
void jits_xslt_config_set_max_output_bytes(JitsXsltConfig *cfg, size_t max_bytes);

/* Sets the maximum template recursion depth. */
void jits_xslt_config_set_max_recursion_depth(JitsXsltConfig *cfg, size_t max_depth);

/* Frees a configuration handle (no-op if NULL). */
void jits_xslt_config_free(JitsXsltConfig *cfg);

/*
 * Compiles an XSLT 1.0 stylesheet from UTF-8 bytes.
 * If xsl_len == 0, xsl_utf8 is treated as a NUL-terminated C string.
 * If cfg == NULL, EngineConfig::secure_defaults() is used.
 * Returns NULL on error (inspect jits_xslt_last_error()).
 */
JitsXsltStylesheet *jits_xslt_parse_stylesheet(
    const char *xsl_utf8,
    size_t xsl_len,
    const JitsXsltConfig *cfg
);

/*
 * Returns the stylesheet's resolved output method ("xml", "html", "text"),
 * or NULL if unspecified or sheet is NULL.
 */
const char *jits_xslt_stylesheet_output_method(const JitsXsltStylesheet *sheet);

/* Frees a compiled stylesheet handle (no-op if NULL). */
void jits_xslt_free_stylesheet(JitsXsltStylesheet *sheet);

/*
 * Applies a compiled stylesheet to UTF-8 XML bytes.
 * - If xml_len == 0, xml_utf8 is treated as a NUL-terminated C string.
 * - params is an optional NULL-terminated array of alternating name, value
 *   UTF-8 strings (mirrors libxslt xsltApplyStylesheet), or NULL.
 * - On JITS_XSLT_OK, *out_buf receives a heap-allocated NUL-terminated UTF-8
 *   string (free with jits_xslt_free_string) and *out_len (if non-NULL)
 *   receives its byte length excluding the NUL terminator.
 */
int jits_xslt_apply_stylesheet(
    const JitsXsltStylesheet *sheet,
    const char *xml_utf8,
    size_t xml_len,
    const char *const *params,
    char **out_buf,
    size_t *out_len
);

/*
 * One-shot convenience transform with secure defaults.
 * Free *out_buf with jits_xslt_free_string().
 */
int jits_xslt_transform(
    const char *xsl_utf8,
    size_t xsl_len,
    const char *xml_utf8,
    size_t xml_len,
    char **out_buf,
    size_t *out_len
);

/* Frees a string allocated by jits_xslt_apply_stylesheet / jits_xslt_transform. */
void jits_xslt_free_string(char *buf);

#ifdef __cplusplus
}
#endif

#endif /* JITS_XSLT_H */
