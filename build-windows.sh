#!/bin/bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
source mobile/release-paths.sh

stage="$PWD/target/windows-packaging"
dist="${WENJIAN_OUTPUT_DIR:-$PWD/交付}"
pdf="$PWD/target/windows-resources/pdf"
archive="$PWD/target/windows-deps/pdfjs-dist-5.4.624.tgz"
digest="5c387457cd03cc2e7b9c9b1ed642e8148d1ba44c3b8e5b5b771526feb24b61b9"
mkdir -p "$stage" "$pdf" "$(dirname "$archive")" "$dist"
if [[ ! -f "$archive" ]]; then
  curl -fsSL --retry 2 https://registry.npmjs.org/pdfjs-dist/-/pdfjs-dist-5.4.624.tgz -o "$archive"
fi
printf '%s  %s\n' "$digest" "$archive" | shasum -a 256 -c -
tar -xzf "$archive" -C "$pdf" --strip-components 1 package/build/pdf.mjs package/build/pdf.worker.mjs package/cmaps package/standard_fonts package/wasm package/LICENSE

# Encode the existing artwork as a multi-resolution Windows icon.
for size in 16 24 32 48 64 128 256; do
  sips -s format png -z "$size" "$size" assets/AppIcon.icns --out "$stage/icon-$size.png" >/dev/null
done
python3 - "$stage" "$pdf" <<'PY'
import struct
import sys
from pathlib import Path

stage, pdf = map(Path, sys.argv[1:])
sizes = (16, 24, 32, 48, 64, 128, 256)
images = [(size, (stage / f"icon-{size}.png").read_bytes()) for size in sizes]
entries = []
offset = 6 + 16 * len(images)
for size, data in images:
    assert struct.unpack_from(">II", data, 16) == (size, size)
    entries.append(struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset))
    offset += len(data)
(stage / "AppIcon.ico").write_bytes(struct.pack("<HHH", 0, 1, len(images)) + b"".join(entries) + b"".join(data for _, data in images))
files = sorted(path for path in pdf.rglob("*") if path.is_file())
dirs = sorted((path for path in pdf.rglob("*") if path.is_dir()), key=lambda path: -len(path.parts))
with (stage / "uninstall-files.nsh").open("w", encoding="utf-8") as output:
    for action, paths in (("Delete", files), ("RMDir", [*dirs, pdf, pdf.parent])):
        for path in paths:
            installed = "\\".join(path.relative_to(pdf.parent.parent).parts)
            assert '"' not in installed and "$" not in installed
            print(f'  {action} "$INSTDIR\\{installed}"', file=output)
PY

export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="${CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER:-x86_64-w64-mingw32-gcc}"
export CC_x86_64_pc_windows_gnu="${CC_x86_64_pc_windows_gnu:-x86_64-w64-mingw32-gcc}"
export AR_x86_64_pc_windows_gnu="${AR_x86_64_pc_windows_gnu:-x86_64-w64-mingw32-ar}"
printf '1 ICON "%s"\n' "$stage/AppIcon.ico" > "$stage/app.rc"
x86_64-w64-mingw32-windres "$stage/app.rc" -O coff -o "$stage/app-icon.o"
target_output="${CARGO_TARGET_DIR:-$PWD/target}/x86_64-pc-windows-gnu/release"
cargo rustc --release --locked --target x86_64-pc-windows-gnu --bin wenjian-windows --features windows-desktop "$@" -- -C "link-arg=$stage/app-icon.o"

loader="$(cargo metadata --locked --offline --format-version 1 --filter-platform x86_64-pc-windows-gnu --features windows-desktop |
  python3 -c 'import json, pathlib, sys; packages = json.load(sys.stdin)["packages"]; print(next(pathlib.Path(p["manifest_path"]).parent for p in packages if p["name"] == "webview2-com-sys") / "x64" / "WebView2Loader.dll")')"
test -s "$loader"

name="Wenjian-Rust-0.2-Windows-x64-Setup.exe"
makensis -V2 "-DWENJIAN_OUTPUT=$stage/$name" "-DWENJIAN_EXE=$target_output/wenjian-windows.exe" "-DWENJIAN_LOADER=$loader" "-DWENJIAN_ICON=$stage/AppIcon.ico" "-DWENJIAN_PDF=$pdf" "-DWENJIAN_UNINSTALL_FILES=$stage/uninstall-files.nsh" windows/installer.nsi
mv -f -- "$stage/$name" "$dist/$name"
(cd "$dist" && shasum -a 256 "$name" > "$name.sha256")
printf '%s\n' "$dist/$name"
