#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${ROOT_DIR}/packages/jits-xslt-polyfill/wasm"

mkdir -p "${OUT_DIR}"

if command -v wasm-pack >/dev/null 2>&1; then
  wasm-pack build "${ROOT_DIR}/crates/jits-xslt-wasm" \
    --target web \
    --release \
    --out-dir "${OUT_DIR}" \
    --out-name jits_xslt_wasm
  rm -f "${OUT_DIR}/.gitignore" "${OUT_DIR}/package.json" "${OUT_DIR}/README.md"
elif command -v wasm-bindgen >/dev/null 2>&1; then
  cargo build --manifest-path "${ROOT_DIR}/Cargo.toml" \
    -p jits-xslt-wasm \
    --target wasm32-unknown-unknown \
    --release
  wasm-bindgen \
    "${ROOT_DIR}/target/wasm32-unknown-unknown/release/jits_xslt_wasm.wasm" \
    --target web \
    --out-dir "${OUT_DIR}" \
    --out-name jits_xslt_wasm
else
  echo "Error: install either wasm-pack (cargo install wasm-pack) or wasm-bindgen-cli (cargo install wasm-bindgen-cli)." >&2
  exit 1
fi

echo "Built jits-xslt-wasm npm bundle into ${OUT_DIR}"
