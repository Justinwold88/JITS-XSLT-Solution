const DEFAULT_SETTINGS = {
  enabled: true,
  allowExternalResources: false,
  siteOverrides: {}
};

const DEFAULT_MAX_OUTPUT_BYTES = 32 * 1024 * 1024;

let wasmModulePromise = null;

async function loadWasmEngine() {
  if (!wasmModulePromise) {
    wasmModulePromise = (async () => {
      const jsUrl = chrome.runtime.getURL("wasm/jits_xslt_wasm.js");
      const wasmUrl = chrome.runtime.getURL("wasm/jits_xslt_wasm_bg.wasm");
      const mod = await import(jsUrl);
      await mod.default(wasmUrl);
      return mod;
    })().catch((err) => {
      wasmModulePromise = null;
      throw err;
    });
  }
  return wasmModulePromise;
}

async function getEngineInfo() {
  try {
    const mod = await loadWasmEngine();
    return {
      loaded: true,
      version: mod.version(),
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
    const mod = await loadWasmEngine();
    const started = performance.now();
    const output =
      typeof mod.transform_with_limits === "function"
        ? mod.transform_with_limits(
            message.xsl,
            message.xml,
            state.maxOutputBytes
          )
        : mod.transform(message.xsl, message.xml);
    const elapsedMs = Math.round((performance.now() - started) * 100) / 100;
    return {
      ok: true,
      output,
      version: mod.version(),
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
