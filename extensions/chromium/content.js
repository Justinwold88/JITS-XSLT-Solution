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

  chrome.runtime.sendMessage(
    { type: "JITS_GET_STATE", origin: window.location.origin },
    (state) => {
      if (chrome.runtime.lastError || !state?.effectiveEnabled) {
        return;
      }

      // Step 3.3 integration hook: replace with jits-xslt-wasm transform once
      // Stylesheet::transform lands in Step 3.2 and WASM bindings are wired.
      window.__JITS_XSLT_DETECTED__ = {
        stylesheetHref,
        allowExternalResources: Boolean(state.allowExternalResources),
        engineStatus: "shell-ready"
      };
    }
  );
})();
