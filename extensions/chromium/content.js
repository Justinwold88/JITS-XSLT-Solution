(() => {
  const contentType = (document.contentType || "").toLowerCase();
  const isXmlDocument =
    contentType.includes("xml") && !contentType.includes("html");

  if (!isXmlDocument) {
    return;
  }

  const INCLUDE_IMPORT_RE =
    /<(?:[A-Za-z_][\w.-]*:)?(?:include|import)\b[^>]*\bhref\s*=\s*(?:"([^"]*)"|'([^']*)')/gi;
  const DOCUMENT_CALL_RE = /\bdocument\s*\(\s*(?:"([^"]*)"|'([^']*)')/g;
  const MAX_PRELOAD_RESOURCES = 32;
  const MAX_PRELOAD_DEPTH = 8;

  function findStylesheetHrefInNodes(nodes) {
    if (!nodes) return null;
    for (const node of nodes) {
      if (
        node.nodeType === Node.PROCESSING_INSTRUCTION_NODE &&
        node.target === "xml-stylesheet"
      ) {
        const match = /href\s*=\s*["']([^"']+)["']/i.exec(node.data || "");
        if (match) {
          return match[1];
        }
      }
    }
    return null;
  }

  function findStylesheetHrefInRawXml(xmlText) {
    const piRegex = /<\?xml-stylesheet\b([\s\S]*?)\?>/gi;
    let piMatch;
    while ((piMatch = piRegex.exec(xmlText)) !== null) {
      const attrs = piMatch[1];
      const hrefMatch = /\bhref\s*=\s*(?:"([^"]+)"|'([^']+)')/i.exec(attrs);
      if (hrefMatch) {
        return hrefMatch[1] || hrefMatch[2];
      }
    }
    return null;
  }

  function discoverResourceUrls(sourceText, baseUrl) {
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
          // Ignore malformed relative references; the core compiler reports them if used.
        }
      }
    }
    return Array.from(discovered);
  }

  async function preloadNestedResources(rootXsl, baseUrl, allowCrossOrigin) {
    const pageOrigin = window.location.origin;
    const resources = {};
    const visited = new Set([baseUrl]);

    let frontier = discoverResourceUrls(rootXsl, baseUrl);
    let depth = 0;

    while (frontier.length > 0 && depth < MAX_PRELOAD_DEPTH) {
      const batch = [];
      for (const url of frontier) {
        if (visited.has(url)) {
          continue;
        }
        const sameOrigin = new URL(url).origin === pageOrigin;
        if (!sameOrigin && !allowCrossOrigin) {
          continue;
        }
        if (visited.size > MAX_PRELOAD_RESOURCES) {
          break;
        }
        visited.add(url);
        batch.push({ url, sameOrigin });
      }

      if (batch.length === 0) {
        break;
      }

      const fetched = await Promise.all(
        batch.map(async ({ url, sameOrigin }) => {
          const resp = await fetch(url, {
            credentials: sameOrigin ? "same-origin" : "omit"
          });
          if (!resp.ok) {
            return null;
          }
          return { url, text: await resp.text() };
        })
      );

      const nextFrontier = [];
      for (const item of fetched) {
        if (!item) continue;
        resources[item.url] = item.text;
        for (const childUrl of discoverResourceUrls(item.text, item.url)) {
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

  function looksLikeXml(output) {
    const trimmed = output.trimStart();
    return trimmed.startsWith("<?xml") || trimmed.startsWith("<svg");
  }

  function renderTransformedOutput(output) {
    const parser = new DOMParser();
    const mimeType = looksLikeXml(output) ? "application/xml" : "text/html";
    const parsed = parser.parseFromString(output, mimeType);
    if (!parsed || !parsed.documentElement) {
      return false;
    }
    if (
      mimeType === "application/xml" &&
      parsed.querySelector("parsererror")
    ) {
      return false;
    }
    const imported = document.importNode(parsed.documentElement, true);
    if (document.documentElement) {
      document.replaceChild(imported, document.documentElement);
    } else {
      document.appendChild(imported);
    }
    return true;
  }

  async function runTransform(state) {
    try {
      const xmlResp = await fetch(window.location.href, {
        credentials: "same-origin"
      });
      if (!xmlResp.ok) {
        window.__JITS_XSLT_RESULT__ = {
          status: "error",
          error: `XML fetch failed (${xmlResp.status})`
        };
        return;
      }
      const xml = await xmlResp.text();

      const viewerSource = document.getElementById("webkit-xml-viewer-source-xml");
      const stylesheetHref =
        findStylesheetHrefInNodes(document.childNodes) ||
        findStylesheetHrefInNodes(viewerSource?.childNodes) ||
        findStylesheetHrefInRawXml(xml);

      if (!stylesheetHref) {
        return;
      }

      let resolvedUrl;
      try {
        resolvedUrl = new URL(stylesheetHref, window.location.href);
      } catch (err) {
        window.__JITS_XSLT_RESULT__ = {
          status: "error",
          error: `Invalid stylesheet URL: ${err.message}`
        };
        return;
      }

      const sameOrigin = resolvedUrl.origin === window.location.origin;
      if (!sameOrigin && !state.allowExternalResources) {
        window.__JITS_XSLT_RESULT__ = {
          status: "blocked",
          stylesheetHref: resolvedUrl.href,
          error: "Cross-origin stylesheet blocked by secure default policy."
        };
        return;
      }

      const xslResp = await fetch(resolvedUrl.href, {
        credentials: sameOrigin ? "same-origin" : "omit"
      });
      if (!xslResp.ok) {
        window.__JITS_XSLT_RESULT__ = {
          status: "error",
          stylesheetHref: resolvedUrl.href,
          error: `Stylesheet fetch failed (${xslResp.status})`
        };
        return;
      }

      const xsl = await xslResp.text();
      const resources = await preloadNestedResources(
        xsl,
        resolvedUrl.href,
        Boolean(state.allowExternalResources)
      );

      const result = await chrome.runtime.sendMessage({
        type: "JITS_TRANSFORM",
        origin: window.location.origin,
        baseUri: resolvedUrl.href,
        resources,
        xml,
        xsl
      });

      if (!result?.ok) {
        window.__JITS_XSLT_RESULT__ = {
          status: "error",
          stylesheetHref: resolvedUrl.href,
          error: result?.error || "Unknown WASM transform error"
        };
        return;
      }

      const rendered = renderTransformedOutput(result.output);
      window.__JITS_XSLT_RESULT__ = {
        status: rendered ? "rendered" : "error",
        stylesheetHref: resolvedUrl.href,
        preloadedCount: Object.keys(resources).length,
        engineVersion: result.version,
        elapsedMs: result.elapsedMs
      };
    } catch (err) {
      window.__JITS_XSLT_RESULT__ = {
        status: "error",
        error: err?.message || String(err)
      };
    }
  }

  chrome.runtime.sendMessage(
    { type: "JITS_GET_STATE", origin: window.location.origin },
    (state) => {
      if (chrome.runtime.lastError || !state?.effectiveEnabled) {
        return;
      }
      runTransform(state);
    }
  );
})();
