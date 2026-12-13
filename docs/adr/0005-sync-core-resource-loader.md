# ADR-0005: Synchronous Core `ResourceLoader` Trait vs. Async Browser Fetch

- **Status**: Accepted
- **Date**: 2026-12-12

## Context
In native environments (CLI, Python, C), loading `xsl:import`, `xsl:include`, or `document()` URIs from disk is synchronous. In browsers, `fetch()` is asynchronous, yet the standard browser `XSLTProcessor` methods (`importStylesheet`, `transformToFragment`, `transformToDocument`) are synchronous.

## Decision
Keep the core `ResourceLoader` trait in `jits-xslt-core` strictly synchronous and pure (defaulting to `NoopResourceLoader`). In `jits-xslt-wasm`, provide an async preloader helper for `xsl:include`/`xsl:import` and known `document()` URIs that populates an in-memory map passed into the synchronous `ResourceLoader` before invoking the core engine, and document the browser sync-vs-async boundary clearly for polyfill users.

## Consequences
- Core engine stays simple, zero-async-runtime, and minimal in WASM binary size.
- Native front ends pay zero async overhead.
- Browser polyfill callers get clean CORS-aware resource loading without blocking the main thread where avoidable.
