# Contributing to JITS-XSLT-Solution

Thank you for your interest in contributing to **JITS-XSLT-Solution**! This repository follows strict engineering standards so the codebase stays memory-safe, auditable, and easy to maintain.

## Ground Rules

1. **No `unsafe` in Core Crates**: `jits-xslt-tree`, `jits-xslt-xpath`, and `jits-xslt-core` enforce `#![forbid(unsafe_code)]`.
2. **Human-Written Core Engine**: Do not submit AI-generated core parser, XPath, or XSLT engine logic. Tooling, test harnesses, docs, and code reviews may use AI assistance, but core algorithms must be human-authored.
3. **Protected `main` Branch**: Never push directly to `main`. All changes land through Pull Requests with passing CI checks.
4. **Regression Test Rule**: Every `fix:` PR **must** include a test (unit, property, or conformance/differential) that fails before the fix and passes after it.
5. **No Secrets in Git**: Never commit API keys, tokens, credentials, or private certificates.

## Commit Message Convention

We follow [Conventional Commits](https://www.conventionalcommits.org/). Keep commits small, focused, and meaningful:

- `feat:` — a new feature or spec capability (e.g., `feat(xpath): implement normalize-space() function`)
- `fix:` — a bug fix with a regression test (e.g., `fix(tree): preserve namespace node document order`)
- `docs:` — documentation or ADR updates (e.g., `docs(adr): add ADR-002 for XML parser trait`)
- `refactor:` — code restructuring with no behavior change
- `test:` — adding or improving tests, fuzz targets, or corpus samples
- `chore:` — build, CI, dependency, or repo maintenance

## Local Development Workflow

1. Create a feature branch from `main`:
   ```bash
   git checkout -b feat/short-description
   ```
2. Make small, logical commits following Conventional Commits.
3. Run all automated checks before opening a PR:
   ```bash
   cargo fmt --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   cargo check --target wasm32-unknown-unknown -p jits-xslt-wasm
   ```
4. Open a Pull Request using the PR template, link the relevant issue, and include benchmark or conformance pass-rate deltas when applicable.

## Architecture Decisions

If your change introduces a significant architectural choice (data structure, parser backend, public API contract, or error-recovery rule), add an Architecture Decision Record under `docs/adr/`.

## License

By contributing, you agree that your contributions will be dual-licensed under the MIT and Apache-2.0 licenses.
