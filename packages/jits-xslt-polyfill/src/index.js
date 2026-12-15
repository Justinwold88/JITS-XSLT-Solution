import { preloadXsltResources } from "./preloader.js";

let wasmModulePromise = null;
let wasmBindings = null;

/**
 * Loads and initializes the `jits-xslt-wasm` WebAssembly module.
 * Safe to call multiple times; subsequent calls return the cached initialization.
 *
 * @param {RequestInfo | URL | Response | BufferSource | WebAssembly.Module} [wasmInput]
 * @returns {Promise<{ version: () => string }>}
 */
export async function init(wasmInput) {
  if (!wasmModulePromise) {
    wasmModulePromise = (async () => {
      const bindings = await import("../wasm/jits_xslt_wasm.js");
      if (typeof bindings.default === "function") {
        await bindings.default(wasmInput);
      }
      wasmBindings = bindings;
      return bindings;
    })().catch((err) => {
      wasmModulePromise = null;
      wasmBindings = null;
      throw err;
    });
  }
  return wasmModulePromise;
}

/**
 * Allows injecting pre-loaded WASM bindings (primarily for tests or custom bundlers).
 *
 * @param {object} bindings
 */
export function _setBindingsForTesting(bindings) {
  wasmBindings = bindings;
  wasmModulePromise = bindings ? Promise.resolve(bindings) : null;
}

function requireBindings() {
  if (!wasmBindings) {
    throw new Error(
      "jits-xslt-solution WASM is not initialized. Call `await init()` before constructing JitsXsltProcessor."
    );
  }
  return wasmBindings;
}

function serializeInputNode(nodeOrString) {
  if (typeof nodeOrString === "string") {
    return { xml: nodeOrString, baseUri: null };
  }
  if (!nodeOrString || typeof nodeOrString !== "object") {
    throw new TypeError("Expected a DOM Node or XML string.");
  }
  const Serializer = globalThis.XMLSerializer;
  if (typeof Serializer !== "function") {
    throw new Error("XMLSerializer is unavailable in this environment.");
  }
  const xml = new Serializer().serializeToString(nodeOrString);
  const baseUri =
    typeof nodeOrString.baseURI === "string" && nodeOrString.baseURI.length > 0
      ? nodeOrString.baseURI
      : null;
  return { xml, baseUri };
}

function parseOutputDocument(output, method) {
  const Parser = globalThis.DOMParser;
  if (typeof Parser !== "function") {
    throw new Error("DOMParser is unavailable in this environment.");
  }
  const parser = new Parser();

  if (method === "html") {
    return parser.parseFromString(output, "text/html");
  }

  if (method === "text") {
    const doc = parser.parseFromString("<transformiix:result xmlns:transformiix=\"http://www.mozilla.org/TransforMiix\"/>", "application/xml");
    if (doc.documentElement) {
      doc.documentElement.textContent = output;
    }
    return doc;
  }

  return parser.parseFromString(output, "application/xml");
}

/**
 * Drop-in Web API `XSLTProcessor` backed by `jits-xslt-wasm`.
 */
export class JitsXsltProcessor {
  #inner;

  /**
   * @param {object} [options]
   * @param {number} [options.maxOutputBytes=0]
   * @param {boolean} [options.allowExternalResources=false]
   */
  constructor(options = {}) {
    const bindings = requireBindings();
    this.#inner = new bindings.WasmXsltProcessor();
    if (typeof options.maxOutputBytes === "number" && options.maxOutputBytes > 0) {
      this.#inner.set_max_output_bytes(Math.floor(options.maxOutputBytes));
    }
    if (typeof options.allowExternalResources === "boolean") {
      this.#inner.set_allow_external_resources(options.allowExternalResources);
    }
  }

  /**
   * Preloads external `xsl:include`, `xsl:import`, and static `document()` resources
   * into this processor's in-memory loader and enables external resource resolution.
   *
   * @param {Node | string} styleNode
   * @param {object} [options]
   * @returns {Promise<Map<string, string>>}
   */
  async preloadResources(styleNode, options = {}) {
    const { xml, baseUri } = serializeInputNode(styleNode);
    const resolvedBase = options.baseUrl || baseUri || undefined;
    const resources = await preloadXsltResources(xml, {
      ...options,
      baseUrl: resolvedBase
    });
    this.#inner.set_allow_external_resources(true);
    if (resolvedBase) {
      this.#inner.set_base_uri(resolvedBase);
    }
    for (const [uri, content] of resources.entries()) {
      this.#inner.set_resource(uri, content);
    }
    return resources;
  }

  /**
   * Registers a single preloaded resource URI in the virtual loader.
   *
   * @param {string} uri
   * @param {string} content
   */
  setResource(uri, content) {
    this.#inner.set_resource(uri, content);
  }

  /**
   * Compiles and stores an XSLT 1.0 stylesheet (`Node` or XML string).
   *
   * @param {Node | string} styleNode
   */
  importStylesheet(styleNode) {
    const { xml, baseUri } = serializeInputNode(styleNode);
    if (baseUri) {
      this.#inner.set_base_uri(baseUri);
    }
    this.#inner.import_stylesheet(xml);
  }

  /**
   * Sets a top-level `xsl:param` value.
   *
   * @param {string | null} namespaceURI
   * @param {string} localName
   * @param {unknown} value
   */
  setParameter(namespaceURI, localName, value) {
    this.#inner.set_parameter(
      namespaceURI ?? null,
      String(localName),
      value === null || value === undefined ? "" : String(value)
    );
  }

  /**
   * Retrieves a previously set top-level `xsl:param` value, or `null`.
   *
   * @param {string | null} namespaceURI
   * @param {string} localName
   * @returns {string | null}
   */
  getParameter(namespaceURI, localName) {
    const val = this.#inner.get_parameter(namespaceURI ?? null, String(localName));
    return val === undefined ? null : val;
  }

  /**
   * Removes a top-level `xsl:param` value.
   *
   * @param {string | null} namespaceURI
   * @param {string} localName
   */
  removeParameter(namespaceURI, localName) {
    this.#inner.remove_parameter(namespaceURI ?? null, String(localName));
  }

  /**
   * Clears all top-level `xsl:param` values.
   */
  clearParameters() {
    this.#inner.clear_parameters();
  }

  /**
   * Transforms an XML `Node` or string and returns the serialized output string.
   *
   * @param {Node | string} source
   * @returns {string}
   */
  transformToString(source) {
    const { xml } = serializeInputNode(source);
    return this.#inner.transform_to_string(xml);
  }

  /**
   * Transforms an XML `Node` into a DOM `Document` (Web API `XSLTProcessor.transformToDocument`).
   *
   * @param {Node} source
   * @returns {Document}
   */
  transformToDocument(source) {
    const output = this.transformToString(source);
    const method = this.#inner.output_method() || "xml";
    return parseOutputDocument(output, method);
  }

  /**
   * Transforms an XML `Node` into a `DocumentFragment` owned by `outputDocument`
   * (Web API `XSLTProcessor.transformToFragment`).
   *
   * @param {Node} source
   * @param {Document} outputDocument
   * @returns {DocumentFragment}
   */
  transformToFragment(source, outputDocument) {
    if (!outputDocument || typeof outputDocument.createDocumentFragment !== "function") {
      throw new TypeError("outputDocument must be a valid DOM Document.");
    }
    const output = this.transformToString(source);
    const method = this.#inner.output_method() || "xml";
    const fragment = outputDocument.createDocumentFragment();

    if (method === "text") {
      fragment.appendChild(outputDocument.createTextNode(output));
      return fragment;
    }

    if (method === "html") {
      const parsed = parseOutputDocument(output, "html");
      const container = parsed.body || parsed.documentElement;
      if (container) {
        while (container.firstChild) {
          fragment.appendChild(outputDocument.importNode(container.firstChild, true));
        }
      }
      return fragment;
    }

    const wrapped = `<_jits_frag_root_>${output}</_jits_frag_root_>`;
    const parsed = parseOutputDocument(wrapped, "xml");
    const root = parsed.documentElement;
    if (root && root.nodeName === "_jits_frag_root_") {
      while (root.firstChild) {
        fragment.appendChild(outputDocument.importNode(root.firstChild, true));
      }
    } else if (root) {
      fragment.appendChild(outputDocument.importNode(root, true));
    }
    return fragment;
  }

  /**
   * Resets the processor, clearing the stylesheet, parameters, and preloaded resources.
   */
  reset() {
    this.#inner.reset();
  }
}

/**
 * Installs `JitsXsltProcessor` as `globalThis.XSLTProcessor`.
 *
 * @param {object} [options]
 * @param {boolean} [options.force=false] Overwrite an existing native `XSLTProcessor`.
 * @returns {boolean} True if the polyfill was installed.
 */
export function installPolyfill(options = {}) {
  const { force = false } = options;
  if (force || typeof globalThis.XSLTProcessor !== "function") {
    globalThis.XSLTProcessor = JitsXsltProcessor;
    return true;
  }
  return false;
}

export { preloadXsltResources };
