# ADR-0004: `libxslt` Error-Recovery Parity & Secure-by-Default Execution

- **Status**: Accepted
- **Date**: 2026-12-12

## Context
The XSLT 1.0 specification leaves several error conditions as "recoverable" (processors may either signal an error or recover with a defined fallback). Production stylesheets written for browsers, `xsltproc`, and `lxml` rely on `libxslt`'s specific recovery behavior. At the same time, untrusted stylesheets and XML inputs are common attack vectors (XXE, billion laughs, infinite recursion).

## Decision
1. Match `libxslt`'s recoverable vs. fatal error choices where the W3C spec permits a choice, verified continuously by differential testing against `xsltproc`. Document every intentional divergence as a `libxslt` bug, spec ambiguity, or tracked `JITS-XSLT-Solution` gap.
2. Ship `EngineConfig::secure_defaults()` with external resource loading disabled, external entity expansion forbidden, and explicit limits on node count, recursion depth, and output size.

## Consequences
- High drop-in compatibility with existing real-world stylesheets.
- Safe out of the box when embedded in browsers, web servers, or multi-tenant pipelines.
