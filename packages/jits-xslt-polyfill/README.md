# `jits-xslt-solution`

Memory-safe, zero-C **XSLT 1.0 + XPath 1.0** WebAssembly `XSLTProcessor` polyfill powered by [`JITS-XSLT-Solution`](https://github.com/Justinwold88/JITS-XSLT-Solution).

## Quick Start (Drop-In Polyfill)

```html
<script type="module" src="https://unpkg.com/jits-xslt-solution/polyfill.js"></script>
```

## Programmatic Usage

```js
import { init, JitsXsltProcessor, installPolyfill } from "jits-xslt-solution";

await init();
installPolyfill(); // Registers globalThis.XSLTProcessor when native support is absent

const processor = new JitsXsltProcessor();
processor.importStylesheet(xslDocOrString);
processor.setParameter(null, "title", "Quarterly Report");

const resultDoc = processor.transformToDocument(xmlDoc);
```

## Async Preloading (`xsl:include`, `xsl:import`, `document()`)

Because the core Rust/WASM engine is synchronous, external resources are fetched asynchronously before compilation and stored in an in-memory map:

```js
const processor = new JitsXsltProcessor();
await processor.preloadResources(xslText, {
  baseUrl: new URL("./styles/main.xsl", window.location.href).href
});
processor.importStylesheet(xslText);
const output = processor.transformToString(xmlText);
```

## Building the WASM Bundle

```bash
./scripts/build_npm_wasm.sh
npm test --prefix packages/jits-xslt-polyfill
```
