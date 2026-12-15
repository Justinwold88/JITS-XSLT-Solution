# JITS XSLT Toggle (Chrome & Edge Extension)

Manifest V3 browser extension for **JITS-XSLT-Solution**, wired to the pure-Rust `jits-xslt-wasm` engine so Chrome and Edge can render `<?xml-stylesheet?>` XML documents without `libxslt`.

## Architecture

- **Background Service Worker (`background.js`)**: Lazily initializes `wasm/jits_xslt_wasm.js` + `wasm/jits_xslt_wasm_bg.wasm` under the extension's own `'wasm-unsafe-eval'` CSP (so target page CSPs cannot block WASM), enforces `chrome.storage.managed` policies (`enabledByDefault`, `allowExternalResources`, `allowedOrigins`, `maxOutputBytes`), and executes `transform_with_limits(xsl, xml, maxOutputBytes)`.
- **Content Script (`content.js`)**: Exits immediately on non-XML documents; on XML pages with `<?xml-stylesheet ... href="..."?>`, fetches the XML and same-origin stylesheet (blocking cross-origin stylesheets unless permitted by policy), sends them to `background.js`, and replaces the raw XML tree view with the rendered HTML/XML DOM.
- **Popup (`popup.html` / `popup.js`)**: Provides global and per-site toggles, live `ON`/`OFF` badge sync, and live `jits-xslt-wasm` version status.

## Build & Load Unpacked Locally (Chrome or Edge)

1. Build the WASM bundle into `extensions/chromium/wasm/` (ignored by Git):

   ```bash
   ./scripts/build_extension_wasm.sh
   ```

   *(Requires `wasm32-unknown-unknown` plus either `wasm-pack` or `wasm-bindgen-cli`.)*

2. Open `chrome://extensions` (or `edge://extensions`) and enable **Developer mode**.
3. Click **Load unpacked** and select `extensions/chromium/`.
4. Pin **JITS XSLT Toggle** — the popup will display `jits-xslt-wasm v0.1.0`.
5. Test on any local XML file with an `<?xml-stylesheet type="text/xsl" href="..."?>` processing instruction served over `http://localhost` (for example, `python3 -m http.server` in a folder containing an XML + XSL pair).
