const DEFAULT_SETTINGS = {
  enabled: true,
  allowExternalResources: false,
  siteOverrides: {}
};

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

  if (Array.isArray(managed.allowedOrigins) && managed.allowedOrigins.length > 0 && origin) {
    effectiveEnabled = effectiveEnabled && managed.allowedOrigins.includes(origin);
  }

  return {
    globalEnabled,
    effectiveEnabled,
    allowExternalResources:
      typeof managed.allowExternalResources === "boolean"
        ? managed.allowExternalResources
        : Boolean(local.allowExternalResources),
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

chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (message?.type === "JITS_GET_STATE") {
    const origin = message.origin || null;
    getEffectiveState(origin).then(sendResponse);
    return true;
  }

  if (message?.type === "JITS_REFRESH_BADGE" && typeof message.tabId === "number") {
    updateBadge(message.tabId, message.url).then(() => sendResponse({ ok: true }));
    return true;
  }

  return false;
});
