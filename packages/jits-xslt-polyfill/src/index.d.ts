export interface PreloadOptions {
  baseUrl?: string;
  fetchFn?: typeof fetch;
  allowCrossOrigin?: boolean;
  maxResources?: number;
  maxDepth?: number;
}

export interface ProcessorOptions {
  maxOutputBytes?: number;
  allowExternalResources?: boolean;
}

export interface InstallPolyfillOptions {
  force?: boolean;
}

export function init(
  wasmInput?: RequestInfo | URL | Response | BufferSource | WebAssembly.Module
): Promise<{ version(): string }>;

export function discoverResourceUrls(sourceText: string, baseUrl: string): string[];

export function preloadXsltResources(
  rootXsl: string,
  options?: PreloadOptions
): Promise<Map<string, string>>;

export class JitsXsltProcessor {
  constructor(options?: ProcessorOptions);
  preloadResources(
    styleNode: Node | string,
    options?: PreloadOptions
  ): Promise<Map<string, string>>;
  setResource(uri: string, content: string): void;
  importStylesheet(styleNode: Node | string): void;
  setParameter(namespaceURI: string | null, localName: string, value: unknown): void;
  getParameter(namespaceURI: string | null, localName: string): string | null;
  removeParameter(namespaceURI: string | null, localName: string): void;
  clearParameters(): void;
  transformToString(source: Node | string): string;
  transformToDocument(source: Node): Document;
  transformToFragment(source: Node, outputDocument: Document): DocumentFragment;
  reset(): void;
}

export function installPolyfill(options?: InstallPolyfillOptions): boolean;
