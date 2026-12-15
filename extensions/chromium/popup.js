const globalToggle = document.getElementById("global-toggle");
const siteToggle = document.getElementById("site-toggle");
const siteRow = document.getElementById("site-row");
const siteOriginLabel = document.getElementById("site-origin");
const statusPill = document.getElementById("status-pill");
const engineStatus = document.getElementById("engine-status");
const externalPolicy = document.getElementById("external-policy");
const managedBanner = document.getElementById("managed-banner");

let activeTab = null;
let activeOrigin = null;

function renderStatus(enabled) {
  statusPill.textContent = enabled ? "ON" : "OFF";
  statusPill.className = `pill ${enabled ? "pill-on" : "pill-off"}`;
}

async function init() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  activeTab = tab || null;

  try {
    if (activeTab?.url && /^https?:\/\//i.test(activeTab.url)) {
      activeOrigin = new URL(activeTab.url).origin;
    }
  } catch {
    activeOrigin = null;
  }

  const [state, engine] = await Promise.all([
    chrome.runtime.sendMessage({
      type: "JITS_GET_STATE",
      origin: activeOrigin
    }),
    chrome.runtime.sendMessage({ type: "JITS_ENGINE_INFO" })
  ]);

  globalToggle.checked = state.globalEnabled;
  renderStatus(state.effectiveEnabled);

  if (engine?.loaded) {
    engineStatus.textContent = `jits-xslt-wasm v${engine.version}`;
  } else {
    engineStatus.textContent = "jits-xslt-wasm (build needed)";
    engineStatus.title =
      engine?.reason || "Run ./scripts/build_extension_wasm.sh";
  }

  externalPolicy.textContent = state.allowExternalResources
    ? "Allowed by policy"
    : "Disabled (secure default)";

  if (state.managedPolicyActive) {
    managedBanner.classList.remove("hidden");
  }

  if (activeOrigin) {
    siteOriginLabel.textContent = activeOrigin;
    siteToggle.checked = state.effectiveEnabled;
  } else {
    siteRow.classList.add("hidden");
  }
}

async function notifyBadge() {
  if (activeTab?.id != null) {
    await chrome.runtime.sendMessage({
      type: "JITS_REFRESH_BADGE",
      tabId: activeTab.id,
      url: activeTab.url
    });
  }
}

globalToggle.addEventListener("change", async () => {
  const enabled = globalToggle.checked;
  await chrome.storage.local.set({ enabled });
  if (activeOrigin) {
    const { siteOverrides = {} } = await chrome.storage.local.get({
      siteOverrides: {}
    });
    delete siteOverrides[activeOrigin];
    await chrome.storage.local.set({ siteOverrides });
    siteToggle.checked = enabled;
  }
  renderStatus(enabled);
  await notifyBadge();
});

siteToggle.addEventListener("change", async () => {
  if (!activeOrigin) return;
  const { siteOverrides = {} } = await chrome.storage.local.get({
    siteOverrides: {}
  });
  siteOverrides[activeOrigin] = siteToggle.checked;
  await chrome.storage.local.set({ siteOverrides });
  renderStatus(siteToggle.checked);
  await notifyBadge();
});

init();
