/**
 * Async preloader for XSLT 1.0 external resources (`xsl:include`, `xsl:import`, `document()`).
 *
 * Mirrors ADR-0005: the core Rust/WASM engine remains 100% synchronous while the
 * browser host pre-fetches referenced URIs into an in-memory map before compilation.
 */

const INCLUDE_IMPORT_RE =
  /<(?:[A-Za-z_][\w.-]*:)?(?:include|import)\b[^>]*\bhref\s*=\s*(?:"([^"]*)"|'([^']*)')/gi;
const DOCUMENT_CALL_RE = /\bdocument\s*\(\s*(?:"([^"]*)"|'([^']*)')/g;

/**
 * Extracts referenced `xsl:include`, `xsl:import`, and static `document('...')` URIs.
 *
 * @param {string} sourceText
 * @param {string} baseUrl
 * @returns {string[]}
 */
export function discoverResourceUrls(sourceText, baseUrl) {
  if (typeof sourceText !== "string" || !sourceText) {
    return [];
  }

  const discovered = new Set();
  for (const regex of [INCLUDE_IMPORT_RE, DOCUMENT_CALL_RE]) {
    regex.lastIndex = 0;
    let match;
    while ((match = regex.exec(sourceText)) !== null) {
      const rawHref = (match[1] ?? match[2] ?? "").trim();
      if (!rawHref || rawHref.startsWith("#")) {
        continue;
      }
      try {
        const resolved = new URL(rawHref, baseUrl);
        if (resolved.protocol === "http:" || resolved.protocol === "https:") {
          discovered.add(resolved.href);
        }
      } catch {
        // Ignore invalid relative URIs; the core compiler will surface a diagnostic if used.
      }
    }
  }
  return Array.from(discovered);
}

/**
 * Recursively fetches `xsl:include`, `xsl:import`, and static `document()` resources.
 *
 * @param {string} rootXsl
 * @param {object} [options]
 * @param {string} [options.baseUrl]
 * @param {typeof fetch} [options.fetchFn]
 * @param {boolean} [options.allowCrossOrigin=false]
 * @param {number} [options.maxResources=32]
 * @param {number} [options.maxDepth=8]
 * @returns {Promise<Map<string, string>>}
 */
export async function preloadXsltResources(rootXsl, options = {}) {
  const {
    baseUrl = typeof globalThis.location?.href === "string"
      ? globalThis.location.href
      : "https://localhost/",
    fetchFn = globalThis.fetch,
    allowCrossOrigin = false,
    maxResources = 32,
    maxDepth = 8
  } = options;

  if (typeof fetchFn !== "function") {
    throw new Error("preloadXsltResources requires a fetch function.");
  }

  const rootOrigin = new URL(baseUrl).origin;
  const resources = new Map();
  const visited = new Set();

  let frontier = discoverResourceUrls(rootXsl, baseUrl);
  let depth = 0;

  while (frontier.length > 0 && depth < maxDepth) {
    const batch = [];
    for (const url of frontier) {
      if (visited.has(url)) {
        continue;
      }
      if (!allowCrossOrigin && new URL(url).origin !== rootOrigin) {
        continue;
      }
      if (visited.size >= maxResources) {
        break;
      }
      visited.add(url);
      batch.push(url);
    }

    if (batch.length === 0) {
      break;
    }

    const fetched = await Promise.all(
      batch.map(async (url) => {
        const res = await fetchFn(url);
        if (!res.ok) {
          throw new Error(`Failed to preload XSLT resource ${url} (${res.status})`);
        }
        const text = await res.text();
        return { url, text };
      })
    );

    const nextFrontier = [];
    for (const { url, text } of fetched) {
      resources.set(url, text);
      for (const childUrl of discoverResourceUrls(text, url)) {
        if (!visited.has(childUrl)) {
          nextFrontier.push(childUrl);
        }
      }
    }
    frontier = nextFrontier;
    depth += 1;
  }

  return resources;
}
