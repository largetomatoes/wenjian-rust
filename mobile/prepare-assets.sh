#!/bin/bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
archive="$PWD/target/windows-deps/pdfjs-dist-5.4.624.tgz"
destination="$1"
mkdir -p "$destination/pdf/build" "$(dirname "$archive")"
if [[ ! -f "$archive" ]]; then
  curl -fLsS --retry 2 https://registry.npmjs.org/pdfjs-dist/-/pdfjs-dist-5.4.624.tgz -o "$archive.part"
  mv "$archive.part" "$archive"
fi
printf '%s  %s\n' '5c387457cd03cc2e7b9c9b1ed642e8148d1ba44c3b8e5b5b771526feb24b61b9' "$archive" | shasum -a 256 -c -
tar -xzf "$archive" -C "$destination/pdf/build" --strip-components 3 package/legacy/build/pdf.mjs package/legacy/build/pdf.worker.mjs
tar -xzf "$archive" -C "$destination/pdf" --strip-components 1 package/cmaps package/standard_fonts package/wasm package/LICENSE
