#!/bin/bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
source mobile/release-paths.sh
stage="$PWD/target/android-packaging"
dist="$PWD/交付"
tools="$PWD/target/mobile-tools"
ndk="${ANDROID_NDK_HOME:-$tools/android-ndk-r28c}"
platform="${WENJIAN_ANDROID_JAR:-$tools/tool-platform/android-35/android.jar}"
build_tools="${WENJIAN_ANDROID_BUILD_TOOLS:-$tools/tool-build/android-15}"
java="${JAVA_HOME:-$tools/openjdk/Contents/Home}"
export JAVA_HOME="$java"
export PATH="$java/bin:$PATH"
target_directory="${CARGO_TARGET_DIR:-$PWD/target}"
clang="$ndk/toolchains/llvm/prebuilt/darwin-x86_64/bin/aarch64-linux-android28-clang"
if [[ ! -x "$clang" || ! -f "$platform" || ! -x "$build_tools/aapt2" || ! -x "$java/bin/javac" ]]; then
  echo "请配置 Android SDK 35、NDK r28c、Build Tools 35 与 JDK 21。" >&2
  exit 1
fi
mkdir -p "$stage/package/lib/arm64-v8a" "$stage/classes" "$stage/dex" "$stage/assets" "$stage/res" "$dist"
cp -R mobile/android/res/. "$stage/res/"
mkdir -p "$stage/res/drawable"
sips -s format png -z 144 144 assets/AppIcon.icns --out "$stage/res/drawable/ic_wenjian.png" >/dev/null
bash mobile/prepare-assets.sh "$stage/assets"

export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$clang"
export CC_aarch64_linux_android="$clang"
export AR_aarch64_linux_android="${clang%/*}/llvm-ar"
cargo build --locked --release --lib --features mobile --target aarch64-linux-android "$@"
"$clang" -shared -fPIC -fvisibility=hidden -Wl,-z,max-page-size=16384 -Wl,--exclude-libs,ALL \
  mobile/android/jni.c "$target_directory/aarch64-linux-android/release/libwenjian_mobile.a" \
  -ldl -llog -lm -o "$stage/package/lib/arm64-v8a/libwenjian_mobile.so"

"$build_tools/aapt2" compile --dir "$stage/res" -o "$stage/compiled-resources.zip"
"$build_tools/aapt2" link -I "$platform" --manifest mobile/android/AndroidManifest.xml \
  -A "$stage/assets" "$stage/compiled-resources.zip" -o "$stage/base.apk"
"$java/bin/javac" -encoding UTF-8 -source 8 -target 8 -classpath "$platform" -d "$stage/classes" \
  mobile/android/src/com/wenjian/rust/mobile/MainActivity.java
(
  cd "$stage/classes"
  "$java/bin/jar" cf "$stage/classes.jar" com
)
"$build_tools/d8" --min-api 28 --lib "$platform" --release --output "$stage/dex" "$stage/classes.jar"
cp "$stage/dex/classes.dex" "$stage/package/"
(
  cd "$stage/package"
  zip -q -0 "$stage/base.apk" classes.dex lib/arm64-v8a/libwenjian_mobile.so
)
"$build_tools/zipalign" -f -P 16 4 "$stage/base.apk" "$stage/aligned.apk"

key_dir="${WENJIAN_ANDROID_KEY_DIRECTORY:-$PWD/.android-signing}"
mkdir -p "$key_dir"
chmod 700 "$key_dir"
keystore="$key_dir/wenjian-rust.p12"
passfile="$key_dir/wenjian-rust.pass"
if [[ ! -f "$keystore" && ! -f "$passfile" ]]; then
  (umask 077
   openssl rand -hex 32 > "$passfile"
   "$java/bin/keytool" -genkeypair -storetype PKCS12 -keystore "$keystore" -storepass:file "$passfile" \
     -alias wenjian-rust -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Wenjian Rust Mobile")
fi
test -s "$keystore" && test -s "$passfile"
name="Wenjian-Rust-0.1-Android-arm64.apk"
"$build_tools/apksigner" sign --ks "$keystore" --ks-pass "file:$passfile" --ks-key-alias wenjian-rust \
  --v4-signing-enabled false --out "$stage/$name" "$stage/aligned.apk"
"$build_tools/apksigner" verify --verbose --print-certs "$stage/$name"
"$build_tools/zipalign" -c -P 16 4 "$stage/$name"
"$build_tools/aapt2" dump badging "$stage/$name"
mv -f "$stage/$name" "$dist/$name"
