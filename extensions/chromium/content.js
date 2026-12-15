(() => {
  const contentType = (document.contentType || "").toLowerCase();
  const isXmlDocument =
    contentType.includes("xml") && !contentType.includes("html");

  if (!isXmlDocument) {
    return;
  }

  let stylesheetHref = null;
  for (const node of document.childNodes) {
    if (
      node.nodeType === Node.PROCESSING_INSTRUCTION_NODE &&
      node.target === "xml-stylesheet"
    ) {
      const match = /href\s*=\s*["']([^"']+)["']/i.exec(node.data || "");
      if (match) {
        stylesheetHref = match[1];
        break;
      }
    }
  }

  if (!stylesheetHref) {
    return;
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

    try {
      const [xmlResp, xslResp] = await Promise.all([
        fetch(window.location.href, { credentials: "same-origin" }),
        fetch(resolvedUrl.href, {
          credentials: sameOrigin ? "same-origin" : "omit"
        })
      ]);

      if (!xmlResp.ok || !xslResp.ok) {
        window.__JITS_XSLT_RESULT__ = {
          status: "error",
          stylesheetHref: resolvedUrl.href,
          error: `Fetch failed (xml=${xmlResp.status}, xsl=${xslResp.status})`
        };
        return;
      }

      const [xml, xsl] = await Promise.all([xmlResp.text(), xslResp.text()]);
      const result = await chrome.runtime.sendMessage({
        type: "JITS_TRANSFORM",
        origin: window.location.origin,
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
        engineVersion: result.version,
        elapsedMs: result.elapsedMs
      };
    } catch (err) {
      window.__JITS_XSLT_RESULT__ = {
        status: "error",
        stylesheetHref: resolvedUrl.href,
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
