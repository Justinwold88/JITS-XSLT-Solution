# Chrome Web Store & Microsoft Edge Add-ons Listing

## Name
JITS XSLT Toggle

## Short Description (<= 132 chars)
Memory-safe pure-Rust/WASM XSLT 1.0 toggle for Chrome and Edge — restores `<?xml-stylesheet?>` XML rendering without C code.

## Detailed Description
Modern Chromium browsers are phasing out built-in `libxslt` XSLT 1.0 support due to C memory-safety risks. **JITS XSLT Toggle** restores client-side XSLT 1.0 rendering for legacy XML portals, RSS/Atom feeds, DocBook/TEI documents, and internal enterprise apps using a pure-Rust, `#![forbid(unsafe_code)]` WebAssembly engine (**JITS-XSLT-Solution**).

### Key Features
- **Zero-C Memory Safety**: Pure-Rust XSLT 1.0 + XPath 1.0 engine compiled to WebAssembly with bounded output and recursion limits.
- **One-Click Global & Per-Site Toggle**: Enable or disable XSLT rendering globally or per origin from the toolbar popup (`ON`/`OFF` badge).
- **Multi-File Stylesheet Support**: Same-origin async preloading for `xsl:include`, `xsl:import`, and `document()`.
- **Enterprise Managed Policy Ready**: Deployable via `ExtensionInstallForcelist` with `managed_schema.json` controls (`enabledByDefault`, `allowedOrigins`, `allowExternalResources`, `maxOutputBytes`).
- **100% Local Processing**: All XML and XSLT transformations happen locally inside your browser; no page data is ever sent to any external server.

## Permission Justifications (for Store Review)
- **`storage`**: Persists global/per-site toggle settings in `chrome.storage.local` and reads optional enterprise policies from `chrome.storage.managed`.
- **`activeTab`**: Reads the current tab's origin so the toolbar popup can display and toggle per-site state.
- **Content script host matches (`http://*/*`, `https://*/*`)**: Detects XML documents declaring a `<?xml-stylesheet?>` processing instruction and replaces Blink's raw XML viewer with the locally rendered HTML/XML output when enabled.

## Privacy Policy Summary
JITS XSLT Toggle collects **zero** personal data, analytics, telemetry, or browsing history. All XML/XSLT processing occurs strictly in-memory inside the local browser WebAssembly sandbox.

## Packaging Command
```bash
./scripts/package_extension.sh
```
Produces `dist/jits-xslt-chromium-v0.1.0.zip` ready for upload to the Chrome Web Store Developer Dashboard and Microsoft Edge Partner Center.
