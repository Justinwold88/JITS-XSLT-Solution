# Releasing JITS-XSLT-Solution

This runbook documents how to cut a tagged release (e.g. `v1.0.0`) and publish packages to crates.io, npm, PyPI, and browser extension stores.

## 1. Cut the GitHub Release Tag

Ensure `main` is green and all versions match (`Cargo.toml`, `crates/jits-xslt-py/{Cargo.toml,pyproject.toml}`, `crates/jits-xslt-c/Cargo.toml`, `packages/jits-xslt-polyfill/package.json`, `extensions/chromium/manifest.json`), then tag and push:

```bash
git checkout main && git pull
git tag -a v1.0.0 -m 'v1.0.0'
git push origin v1.0.0
```

Pushing `v*` triggers `.github/workflows/release.yml`, which automatically builds and attaches to the GitHub Release:
- Cross-platform `jits-xslt` CLI binaries (Linux x86_64, macOS arm64, Windows x86_64)
- Cross-platform C API SDK archives (`libjits_xslt_c` + `include/jits_xslt.h`)
- Python wheels & sdist (`jits_xslt`) for Linux (`manylinux`), macOS, and Windows
- npm polyfill tarball (`jits-xslt-solution-1.0.0.tgz`)
- Chrome / Edge MV3 extension store bundle (`jits-xslt-chromium-v1.0.0.zip`)
- `SHA256SUMS.txt` checksums for all artifacts

## 2. Publish Crates to crates.io (Topological Order)

Publish in dependency order (allow ~30 seconds between crates for the crates.io index to update):

```bash
cargo publish -p jits-xslt-tree
cargo publish -p jits-xslt-xpath
cargo publish -p jits-xslt-core
cargo publish -p jits-xslt-cli
cargo publish -p jits-xslt-wasm
```

## 3. Publish npm Polyfill

```bash
cd packages/jits-xslt-polyfill
npm run build:wasm
npm test
npm publish --access public
```

## 4. Publish Python Wheels to PyPI

Download the `python-wheels` artifacts from the GitHub Release (or workflow run) and upload with `twine`:

```bash
python3 -m pip install --upgrade twine
twine upload dist/wheels/*
```

## 5. Submit Chrome / Edge MV3 Extension

Upload `jits-xslt-chromium-v1.0.0.zip` from the GitHub Release to the Chrome Web Store Developer Dashboard and Microsoft Edge Add-ons Partner Center using the listing copy in `extensions/chromium/STORE_LISTING.md`.
