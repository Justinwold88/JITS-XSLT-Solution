# JITS XSLT Toggle (Chrome & Edge Extension Shell)

Manifest V3 browser extension shell for **JITS-XSLT-Solution**, designed to run side by side with Phase 3 (`jits-xslt-core`) and wire directly into `jits-xslt-wasm` once Step 3.2–3.3 runtime execution lands.

## Features in This Shell

- **Global & per-site on/off toggle** with live toolbar badge (`ON` / `OFF`).
- **WASM-ready Manifest V3 CSP** (`script-src 'self' 'wasm-unsafe-eval'`).
- **Zero-cost XML stylesheet detector** (`content.js` exits immediately on non-XML pages and detects `<?xml-stylesheet ... href="..."?>`).
- **Enterprise policy ready**: ships `managed_schema.json` for `chrome.storage.managed` (`enabledByDefault`, `allowExternalResources`, `allowedOrigins`, `maxOutputBytes`), compatible with Chrome/Edge `ExtensionInstallForcelist` deployments.

## Load Unpacked Locally (Chrome or Edge)

1. Open `chrome://extensions` (or `edge://extensions`).
2. Enable **Developer mode**.
3. Click **Load unpacked** and select `extensions/chromium/`.
4. Pin **JITS XSLT Toggle** to verify the `ON`/`OFF` badge and per-site toggle popup.

## Side-by-Side Wiring Plan

- **Step 3.2**: Complete `Stylesheet::transform` in `jits-xslt-core`.
- **Step 3.3**: Export `XsltProcessor` WASM bindings from `jits-xslt-wasm` into `extensions/chromium/wasm/` and replace the `content.js` hook to fetch same-origin stylesheets and render transformed HTML/XML live.
