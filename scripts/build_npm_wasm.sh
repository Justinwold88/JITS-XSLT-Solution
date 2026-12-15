#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${ROOT_DIR}/packages/jits-xslt-polyfill/wasm"

mkdir -p "${OUT_DIR}"

if command -v wasm-bindgen >/dev/null 2>&1; then
  cargo build --manifest-path "${ROOT_DIR}/Cargo.toml" \
    -p jits-xslt-wasm \
    --target wasm32-unknown-unknown \
    --profile wasm-release
  wasm-bindgen \
    "${ROOT_DIR}/target/wasm32-unknown-unknown/wasm-release/jits_xslt_wasm.wasm" \
    --target web \
    --out-dir "${OUT_DIR}" \
    --out-name jits_xslt_wasm
elif command -v wasm-pack >/dev/null 2>&1; then
  wasm-pack build "${ROOT_DIR}/crates/jits-xslt-wasm" \
    --target web \
    --profile wasm-release \
    --out-dir "${OUT_DIR}" \
    --out-name jits_xslt_wasm
  rm -f "${OUT_DIR}/.gitignore" "${OUT_DIR}/package.json" "${OUT_DIR}/README.md"
else
  echo "Error: install either wasm-bindgen-cli (cargo install wasm-bindgen-cli) or wasm-pack (cargo install wasm-pack)." >&2
  exit 1
fi

WASM_FILE="${OUT_DIR}/jits_xslt_wasm_bg.wasm"
if command -v wasm-opt >/dev/null 2>&1 && [[ -f "${WASM_FILE}" ]]; then
  wasm-opt -Oz --strip-debug \
    --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals \
    "${WASM_FILE}" -o "${WASM_FILE}" \
    || echo "wasm-opt skipped; using wasm-release output"
fi

echo "Built jits-xslt-wasm npm bundle into ${OUT_DIR}"
if [[ -f "${WASM_FILE}" ]]; then
  python3 - "${WASM_FILE}" << 'EOF'
import gzip, os, sys
p = sys.argv[1]
raw = os.path.getsize(p)
gz = len(gzip.compress(open(p, "rb").read(), compresslevel=9))
print(f"WASM size: {raw:,} bytes raw ({raw/1024:.1f} KiB) | {gz:,} bytes gzip-9 ({gz/1024:.1f} KiB)")
EOF
fi
