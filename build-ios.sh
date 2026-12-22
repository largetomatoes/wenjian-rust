#!/bin/bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
source mobile/release-paths.sh
dist="${WENJIAN_OUTPUT_DIR:-$PWD/交付}"
stage="$PWD/target/ios-packaging"
artifacts="${CARGO_TARGET_DIR:-$PWD/target}"
mkdir -p "$stage" "$dist"
bash mobile/prepare-assets.sh "$stage/assets"

build() {
  local name="$1" sdk="$2" target="$3" swift_target="$4"
  local root="$stage/$name" app="$stage/$name/Wenjian.app"
  mkdir -p "$app"
  export SDKROOT="$(xcrun --sdk "$sdk" --show-sdk-path)"
  export IPHONEOS_DEPLOYMENT_TARGET=18.0
  cargo build --locked --release --lib --features mobile --target "$target" "${cargo_args[@]}"
  xcrun --sdk "$sdk" swiftc -parse-as-library -O -target "$swift_target" -sdk "$SDKROOT" \
    -module-cache-path "$stage/SwiftCache" -framework WebKit -framework UIKit -framework Security \
    -L "$artifacts/$target/release" -lwenjian_mobile mobile/ios/Wenjian.swift -o "$app/Wenjian"
  cp mobile/ios/Info.plist "$app/Info.plist"
  plutil -insert CFBundleSupportedPlatforms -json "[\"$([[ "$sdk" == iphoneos ]] && echo iPhoneOS || echo iPhoneSimulator)\"]" "$app/Info.plist" || true
  rsync -a "$stage/assets/" "$app/assets/"
  sips -s format png -z 180 180 assets/AppIcon.icns --out "$app/AppIcon60x60@3x.png" >/dev/null
  sips -s format png -z 120 120 assets/AppIcon.icns --out "$app/AppIcon60x60@2x.png" >/dev/null
  sips -s format png -z 152 152 assets/AppIcon.icns --out "$app/AppIcon76x76@2x.png" >/dev/null
  sips -s format png -z 167 167 assets/AppIcon.icns --out "$app/AppIcon83.5x83.5@2x.png" >/dev/null
  plutil -lint "$app/Info.plist"
  if [[ "$sdk" == iphonesimulator ]]; then
    codesign --force --sign - "$app"
    codesign --verify --strict "$app"
    ditto -c -k --norsrc --keepParent "$app" "$dist/Wenjian-Rust-0.2-iOS-Simulator-arm64.zip"
  else
    mkdir -p "$root/Payload"
    ditto "$app" "$root/Payload/Wenjian.app"
    ditto -c -k --norsrc --keepParent "$root/Payload" "$dist/Wenjian-Rust-0.2-iOS-Unsigned.ipa"
  fi
  file "$app/Wenjian"
}

cargo_args=("$@")
build simulator iphonesimulator aarch64-apple-ios-sim arm64-apple-ios18.0-simulator
build device iphoneos aarch64-apple-ios arm64-apple-ios18.0
