import test from "node:test";
import assert from "node:assert/strict";

import {
  _setBindingsForTesting,
  installPolyfill,
  JitsXsltProcessor
} from "../src/index.js";
import { discoverResourceUrls, preloadXsltResources } from "../src/preloader.js";

function createMockBindings() {
  class MockWasmXsltProcessor {
    constructor() {
      this.maxOutputBytes = 0;
      this.allowExternal = false;
      this.baseUri = null;
      this.resources = new Map();
      this.params = new Map();
      this.stylesheet = null;
    }
    set_max_output_bytes(n) {
      this.maxOutputBytes = n;
    }
    set_allow_external_resources(allow) {
      this.allowExternal = allow;
    }
    set_base_uri(uri) {
      this.baseUri = uri || null;
    }
    set_resource(uri, content) {
      this.resources.set(uri, content);
    }
    clear_resources() {
      this.resources.clear();
    }
    set_parameter(ns, local, value) {
      this.params.set(`${ns ?? ""}#${local}`, value);
    }
    get_parameter(ns, local) {
      return this.params.get(`${ns ?? ""}#${local}`);
    }
    remove_parameter(ns, local) {
      this.params.delete(`${ns ?? ""}#${local}`);
    }
    clear_parameters() {
      this.params.clear();
    }
    import_stylesheet(xsl) {
      this.stylesheet = xsl;
    }
    output_method() {
      if (this.stylesheet?.includes('method="html"')) return "html";
      if (this.stylesheet?.includes('method="text"')) return "text";
      return "xml";
    }
    transform_to_string(xml) {
      if (!this.stylesheet) {
        throw new Error("no stylesheet imported");
      }
      const greeting = this.params.get("#greeting") ?? "default";
      return `${greeting}:${xml}`;
    }
    reset() {
      this.stylesheet = null;
      this.params.clear();
      this.resources.clear();
      this.baseUri = null;
    }
  }

  return { WasmXsltProcessor: MockWasmXsltProcessor };
}

test("JitsXsltProcessor manages parameters, string transforms, and reset", () => {
  _setBindingsForTesting(createMockBindings());
  const proc = new JitsXsltProcessor({ maxOutputBytes: 4096 });
  proc.importStylesheet('<xsl:stylesheet method="text"/>');
  proc.setParameter(null, "greeting", "hi");
  assert.equal(proc.getParameter(null, "greeting"), "hi");
  assert.equal(proc.transformToString("<doc/>"), "hi:<doc/>");

  proc.removeParameter(null, "greeting");
  assert.equal(proc.getParameter(null, "greeting"), null);
  assert.equal(proc.transformToString("<doc/>"), "default:<doc/>");

  proc.setParameter(null, "greeting", "temp");
  proc.clearParameters();
  assert.equal(proc.getParameter(null, "greeting"), null);

  proc.reset();
  assert.throws(() => proc.transformToString("<doc/>"), /no stylesheet imported/);
});

test("installPolyfill respects existing XSLTProcessor unless force=true", () => {
  const original = globalThis.XSLTProcessor;
  try {
    globalThis.XSLTProcessor = function NativeStub() {};
    assert.equal(installPolyfill(), false);
    assert.notEqual(globalThis.XSLTProcessor, JitsXsltProcessor);

    assert.equal(installPolyfill({ force: true }), true);
    assert.equal(globalThis.XSLTProcessor, JitsXsltProcessor);

    delete globalThis.XSLTProcessor;
    assert.equal(installPolyfill(), true);
    assert.equal(globalThis.XSLTProcessor, JitsXsltProcessor);
  } finally {
    if (original === undefined) {
      delete globalThis.XSLTProcessor;
    } else {
      globalThis.XSLTProcessor = original;
    }
  }
});

test("discoverResourceUrls and preloadXsltResources resolve nested includes safely", async () => {
  const rootXsl = `
    <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:include href="common/header.xsl"/>
      <xsl:import href="https://evil.example/remote.xsl"/>
      <xsl:template match="/">
        <xsl:value-of select="document('../data/config.xml')/cfg"/>
      </xsl:template>
    </xsl:stylesheet>
  `;

  const urls = discoverResourceUrls(rootXsl, "https://app.example/xsl/main.xsl");
  assert.deepEqual(urls, [
    "https://app.example/xsl/common/header.xsl",
    "https://evil.example/remote.xsl",
    "https://app.example/data/config.xml"
  ]);

  const files = new Map([
    [
      "https://app.example/xsl/common/header.xsl",
      '<xsl:stylesheet><xsl:include href="footer.xsl"/></xsl:stylesheet>'
    ],
    ["https://app.example/xsl/common/footer.xsl", "<xsl:stylesheet/>"],
    ["https://app.example/data/config.xml", "<cfg>ok</cfg>"],
    ["https://evil.example/remote.xsl", "<xsl:stylesheet/>"]
  ]);

  const loaded = await preloadXsltResources(rootXsl, {
    baseUrl: "https://app.example/xsl/main.xsl",
    fetchFn: async (url) => ({
      ok: files.has(url),
      status: files.has(url) ? 200 : 404,
      text: async () => files.get(url)
    })
  });

  // Cross-origin https://evil.example/remote.xsl is blocked by default.
  assert.equal(loaded.size, 3);
  assert.equal(loaded.has("https://app.example/xsl/common/header.xsl"), true);
  assert.equal(loaded.has("https://app.example/xsl/common/footer.xsl"), true);
  assert.equal(loaded.has("https://app.example/data/config.xml"), true);
  assert.equal(loaded.has("https://evil.example/remote.xsl"), false);
});

test("JitsXsltProcessor.preloadResources registers fetched resources into WASM", async () => {
  _setBindingsForTesting(createMockBindings());
  const proc = new JitsXsltProcessor();
  const rootXsl = '<xsl:stylesheet><xsl:include href="sub.xsl"/></xsl:stylesheet>';

  const map = await proc.preloadResources(rootXsl, {
    baseUrl: "https://app.example/main.xsl",
    fetchFn: async (url) => ({
      ok: true,
      status: 200,
      text: async () => `loaded:${url}`
    })
  });

  assert.equal(map.get("https://app.example/sub.xsl"), "loaded:https://app.example/sub.xsl");
});
