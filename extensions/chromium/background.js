import initWasm, {
  WasmXsltProcessor,
  transform,
  transform_with_limits,
  version
} from "./wasm/jits_xslt_wasm.js";

const DEFAULT_SETTINGS = {
  enabled: true,
  allowExternalResources: false,
  siteOverrides: {}
};

const DEFAULT_MAX_OUTPUT_BYTES = 32 * 1024 * 1024;

let wasmReadyPromise = null;

async function ensureWasmReady() {
  if (!wasmReadyPromise) {
    wasmReadyPromise = (async () => {
      const wasmUrl = chrome.runtime.getURL("wasm/jits_xslt_wasm_bg.wasm");
      const response = await fetch(wasmUrl);
      if (!response.ok) {
        throw new Error(`Failed to fetch WASM binary (${response.status})`);
      }
      const bytes = await response.arrayBuffer();
      await initWasm(bytes);
    })().catch((err) => {
      wasmReadyPromise = null;
      throw err;
    });
  }
  return wasmReadyPromise;
}

async function getEngineInfo() {
  try {
    await ensureWasmReady();
    return {
      loaded: true,
      version: version(),
      reason: null
    };
  } catch (err) {
    return {
      loaded: false,
      version: null,
      reason:
        err?.message ||
        "WASM bundle missing — run ./scripts/build_extension_wasm.sh"
    };
  }
}

async function getManagedPolicy() {
  try {
    return (await chrome.storage.managed.get(null)) || {};
  } catch {
    return {};
  }
}

async function getEffectiveState(origin) {
  const [local, managed] = await Promise.all([
    chrome.storage.local.get(DEFAULT_SETTINGS),
    getManagedPolicy()
  ]);

  const globalEnabled =
    typeof managed.enabledByDefault === "boolean"
      ? managed.enabledByDefault
      : Boolean(local.enabled);

  const siteOverrides = local.siteOverrides || {};
  let effectiveEnabled = globalEnabled;

  if (origin && Object.prototype.hasOwnProperty.call(siteOverrides, origin)) {
    effectiveEnabled = Boolean(siteOverrides[origin]);
  }

  if (
    Array.isArray(managed.allowedOrigins) &&
    managed.allowedOrigins.length > 0 &&
    origin
  ) {
    effectiveEnabled =
      effectiveEnabled && managed.allowedOrigins.includes(origin);
  }

  const maxOutputBytes =
    typeof managed.maxOutputBytes === "number" && managed.maxOutputBytes > 0
      ? Math.floor(managed.maxOutputBytes)
      : DEFAULT_MAX_OUTPUT_BYTES;

  return {
    globalEnabled,
    effectiveEnabled,
    allowExternalResources:
      typeof managed.allowExternalResources === "boolean"
        ? managed.allowExternalResources
        : Boolean(local.allowExternalResources),
    maxOutputBytes,
    managedPolicyActive: Object.keys(managed).length > 0,
    siteOverrides
  };
}

async function updateBadge(tabId, url) {
  let origin = null;
  try {
    if (url && /^https?:\/\//i.test(url)) {
      origin = new URL(url).origin;
    }
  } catch {
    origin = null;
  }

  const state = await getEffectiveState(origin);
  const text = state.effectiveEnabled ? "ON" : "OFF";
  const color = state.effectiveEnabled ? "#10b981" : "#64748b";

  await chrome.action.setBadgeText({ tabId, text });
  await chrome.action.setBadgeBackgroundColor({ tabId, color });
}

function runWasmTransform(message, state) {
  const preloadedEntries =
    message.resources && typeof message.resources === "object"
      ? Object.entries(message.resources).filter(
          ([k, v]) => typeof k === "string" && typeof v === "string"
        )
      : [];

  if (
    typeof WasmXsltProcessor === "function" &&
    (preloadedEntries.length > 0 || typeof message.baseUri === "string")
  ) {
    const processor = new WasmXsltProcessor();
    try {
      processor.set_max_output_bytes(state.maxOutputBytes);
      if (typeof message.baseUri === "string" && message.baseUri.length > 0) {
        processor.set_base_uri(message.baseUri);
      }
      if (preloadedEntries.length > 0) {
        processor.set_allow_external_resources(true);
        for (const [uri, content] of preloadedEntries) {
          processor.set_resource(uri, content);
        }
      }
      processor.import_stylesheet(message.xsl);
      return processor.transform_to_string(message.xml);
    } finally {
      if (typeof processor.free === "function") {
        processor.free();
      }
    }
  }

  return typeof transform_with_limits === "function"
    ? transform_with_limits(message.xsl, message.xml, state.maxOutputBytes)
    : transform(message.xsl, message.xml);
}

async function handleTransform(message) {
  const origin = message.origin || null;
  const state = await getEffectiveState(origin);
  if (!state.effectiveEnabled) {
    return { ok: false, error: "JITS XSLT is disabled for this origin." };
  }

  if (typeof message.xsl !== "string" || typeof message.xml !== "string") {
    return { ok: false, error: "Invalid XSLT/XML payload." };
  }

  try {
    await ensureWasmReady();
    const started = performance.now();
    const output = runWasmTransform(message, state);
    const elapsedMs = Math.round((performance.now() - started) * 100) / 100;
    return {
      ok: true,
      output,
      version: version(),
      elapsedMs
    };
  } catch (err) {
    return {
      ok: false,
      error: typeof err === "string" ? err : err?.message || String(err)
    };
  }
}

chrome.runtime.onInstalled.addListener(async () => {
  const existing = await chrome.storage.local.get(null);
  if (typeof existing.enabled !== "boolean") {
    await chrome.storage.local.set(DEFAULT_SETTINGS);
  }
});

chrome.tabs.onActivated.addListener(async ({ tabId }) => {
  try {
    const tab = await chrome.tabs.get(tabId);
    await updateBadge(tabId, tab.url);
  } catch {
    // Tab closed before badge update.
  }
});

chrome.tabs.onUpdated.addListener(async (tabId, changeInfo, tab) => {
  if (changeInfo.status === "complete" || changeInfo.url) {
    await updateBadge(tabId, changeInfo.url || tab.url);
  }
});

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (message?.type === "JITS_GET_STATE") {
    getEffectiveState(message.origin || null).then(sendResponse);
    return true;
  }

  if (message?.type === "JITS_ENGINE_INFO") {
    getEngineInfo().then(sendResponse);
    return true;
  }

  if (message?.type === "JITS_TRANSFORM") {
    handleTransform(message).then(sendResponse);
    return true;
  }

  if (
    message?.type === "JITS_REFRESH_BADGE" &&
    typeof message.tabId === "number"
  ) {
    updateBadge(message.tabId, message.url).then(() =>
      sendResponse({ ok: true })
    );
    return true;
  }

  return false;
});
