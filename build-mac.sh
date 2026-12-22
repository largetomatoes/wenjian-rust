#!/bin/zsh
set -euo pipefail
cd -- "${0:A:h}"

# Reuse the existing workspace cache when available. A standalone checkout can
# use Cargo's normal cache and run without --offline the first time.
if [[ -z "${CARGO_HOME:-}" && -d "$PWD/../问间Rust试验/tools/cargo/registry" ]]; then
  export CARGO_HOME="$PWD/../问间Rust试验/tools/cargo"
fi
export MACOSX_DEPLOYMENT_TARGET=13.0
export CARGO_ENCODED_RUSTFLAGS="${CARGO_ENCODED_RUSTFLAGS:+$CARGO_ENCODED_RUSTFLAGS$'\x1f'}--remap-path-prefix=$PWD=/src/wenjian"
build_output="${CARGO_TARGET_DIR:-$PWD/target}/release"
ocr_bundle="$PWD/target/ocr-mac/bundle"
ocr_version="tesseract-5.5.1_leptonica-1.86.0_tessdata-fast-4.1.0_$(uname -m)_portable-paths"
if [[ ! -f "$ocr_bundle/version" || "$(<"$ocr_bundle/version")" != "$ocr_version" ||
      ! -s "$ocr_bundle/licenses/Tesseract-and-tessdata-Apache-2.0.txt" ||
      ! -s "$ocr_bundle/licenses/Leptonica-BSD-2-Clause.txt" ]]; then
  if (( ${@[(Ie)--offline]} )); then
    printf '%s\n' '请先运行 /bin/zsh ./prepare-ocr-mac.sh，准备中英文离线识别资料。' >&2
    exit 1
  fi
  /bin/zsh ./prepare-ocr-mac.sh
fi
cargo build --locked --release --bin wenjian-local "$@"

destination="${WENJIAN_MAC_OUTPUT_DIR:-$PWD/交付}"
mkdir -p -- "$destination"
destination="$(cd -- "$destination" && pwd)"
staging="$(mktemp -d "$destination/.build-XXXXXX")"
cleanup() { rm -rf -- "$staging"; }
trap cleanup EXIT
name="问间·Rust"
bundle="$staging/$name.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
install -m 755 "$build_output/wenjian-local" "$bundle/Contents/MacOS/WenjianLocal"
mkdir -p "$bundle/Contents/Frameworks" "$bundle/Contents/Resources/offline-ocr"
install -m 755 "$ocr_bundle/libwenjian-ocr.dylib" "$bundle/Contents/Frameworks/libwenjian-ocr.dylib"
cp -R "$ocr_bundle/models" "$ocr_bundle/licenses" "$bundle/Contents/Resources/offline-ocr/"
icon="${WENJIAN_NATIVE_ICON:-$PWD/assets/AppIcon.icns}"
if [[ -f "$icon" ]]; then
  install -m 644 "$icon" "$bundle/Contents/Resources/AppIcon.icns"
fi
cat > "$bundle/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>CFBundleIdentifier</key><string>com.wenjian.local-rust.native-preview</string>
    <key>CFBundleName</key><string>问间·Rust</string>
    <key>CFBundleDisplayName</key><string>问间·Rust</string>
    <key>CFBundleIconFile</key><string>AppIcon.icns</string>
    <key>CFBundleExecutable</key><string>WenjianLocal</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>0.2.0</string>
    <key>CFBundleVersion</key><string>57</string>
    <key>LSMinimumSystemVersion</key><string>13.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
if [[ "${WENJIAN_MAC_CANDIDATE:-0}" == 1 ]]; then
  plutil -replace CFBundleIdentifier -string com.wenjian.local-rust.mac-candidate "$bundle/Contents/Info.plist"
  plutil -replace CFBundleDisplayName -string '问间·Mac 验收版' "$bundle/Contents/Info.plist"
  name="问间·Mac 验收版"
fi
codesign --force --sign - "$bundle/Contents/Frameworks/libwenjian-ocr.dylib"
codesign --force --sign - "$bundle"
codesign --verify --deep --strict "$bundle"

output="$destination/$name.app"
if [[ -e "$output" ]]; then
  mv -- "$output" "$staging/previous.app"
fi
if ! mv -- "$bundle" "$output"; then
  if [[ -e "$staging/previous.app" ]]; then
    mv -- "$staging/previous.app" "$output"
  fi
  exit 1
fi
archive_arch="$(uname -m)"
if [[ "$archive_arch" == x86_64 ]]; then archive_arch=x64; fi
archive="$destination/${WENJIAN_MAC_ARCHIVE_NAME:-Wenjian-Rust-0.2-macOS-$archive_arch.zip}"
# Keep the ZIP entry name readable in extractors that assume legacy filename encoding.
ditto "$output" "$staging/Wenjian.app"
codesign --verify --deep --strict "$staging/Wenjian.app"
ditto -c -k --norsrc --keepParent "$staging/Wenjian.app" "$staging/$(basename "$archive")"
mv -f -- "$staging/$(basename "$archive")" "$archive"
printf '%s\n' "$output" "$archive"
