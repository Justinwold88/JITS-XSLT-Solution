#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EXT_DIR="${ROOT_DIR}/extensions/chromium"
DIST_DIR="${ROOT_DIR}/dist"

"${ROOT_DIR}/scripts/build_extension_wasm.sh"

VERSION="$(python3 -c "import json; print(json.load(open('${EXT_DIR}/manifest.json'))['version'])")"
WASM_FILE="${EXT_DIR}/wasm/jits_xslt_wasm_bg.wasm"

for required in \
  "${EXT_DIR}/manifest.json" \
  "${EXT_DIR}/background.js" \
  "${EXT_DIR}/content.js" \
  "${EXT_DIR}/popup.html" \
  "${EXT_DIR}/popup.js" \
  "${EXT_DIR}/managed_schema.json" \
  "${EXT_DIR}/wasm/jits_xslt_wasm.js" \
  "${WASM_FILE}"
do
  if [[ ! -f "${required}" ]]; then
    echo "Error: missing required extension file: ${required}" >&2
    exit 1
  fi
done

mkdir -p "${DIST_DIR}"
ZIP_PATH="${DIST_DIR}/jits-xslt-chromium-v${VERSION}.zip"
rm -f "${ZIP_PATH}"

python3 - "${EXT_DIR}" "${ZIP_PATH}" "${WASM_FILE}" << 'EOF'
import gzip, os, sys, zipfile

ext_dir, zip_path, wasm_file = sys.argv[1], sys.argv[2], sys.argv[3]
skip_names = {"README.md", "STORE_LISTING.md", ".DS_Store"}

with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED) as zf:
    for root, dirs, files in os.walk(ext_dir):
        dirs[:] = sorted(d for d in dirs if not d.startswith("."))
        for fname in sorted(files):
            if fname.startswith(".") or fname in skip_names:
                continue
            full = os.path.join(root, fname)
            rel = os.path.relpath(full, ext_dir)
            zf.write(full, rel)

raw_bytes = os.path.getsize(wasm_file)
with open(wasm_file, "rb") as f:
    gz_bytes = len(gzip.compress(f.read(), compresslevel=9))

print(f"Packaged store ZIP: {zip_path} ({os.path.getsize(zip_path):,} bytes)")
print(f"WASM binary size:   {raw_bytes:,} bytes raw | {gz_bytes:,} bytes gzip-9 ({gz_bytes / 1024:.1f} KiB)")
EOF
