#!/bin/zsh
set -euo pipefail
cd -- "${0:A:h}"

ocr_dir="$PWD/target/ocr-mac"
sources="${WENJIAN_OCR_DOWNLOAD_DIR:-$ocr_dir/downloads}"
cmake_bin="${WENJIAN_CMAKE:-cmake}"
version="tesseract-5.5.1_leptonica-1.86.0_tessdata-fast-4.1.0_$(uname -m)_portable-paths"
mkdir -p "$sources" "$ocr_dir"

fetch() {
  local url="$1" sha="$2" file="$sources/$3"
  if [[ ! -f "$file" ]]; then
    curl -fLsS --proto '=https' --retry 2 --max-time 120 "$url" -o "$file.part"
    mv -- "$file.part" "$file"
  fi
  printf '%s  %s\n' "$sha" "$file" | shasum -a 256 --check --status
}

fetch https://codeload.github.com/DanBloomberg/leptonica/tar.gz/refs/tags/1.86.0 \
  b4447faf61a8786a9b211d58d4103d85d47fd3a5dd418d5a6bc525d41db54ccc leptonica.tar.gz
fetch https://codeload.github.com/tesseract-ocr/tesseract/tar.gz/refs/tags/5.5.1 \
  a7a3f2a7420cb6a6a94d80c24163e183cf1d2f1bed2df3bbc397c81808a57237 tesseract.tar.gz
fetch https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/4.1.0/chi_sim.traineddata \
  a5fcb6f0db1e1d6d8522f39db4e848f05984669172e584e8d76b6b3141e1f730 chi_sim.traineddata
fetch https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/4.1.0/eng.traineddata \
  7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2 eng.traineddata

work="$ocr_dir/build-$version"
prefix="$work/install"
mkdir -p "$work" "$prefix"
tar -xf "$sources/leptonica.tar.gz" -C "$work"
tar -xf "$sources/tesseract.tar.gz" -C "$work"
source_map="-ffile-prefix-map=\"$work\"=/src/wenjian/ocr"
common=("-DCMAKE_C_FLAGS:STRING=$source_map" "-DCMAKE_CXX_FLAGS:STRING=$source_map"
        -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0 -DBUILD_SHARED_LIBS=OFF
        -DCMAKE_INSTALL_LIBDIR=lib "-DCMAKE_INSTALL_PREFIX=$prefix"
        "-DCMAKE_OSX_ARCHITECTURES=$(uname -m)" -DCMAKE_POSITION_INDEPENDENT_CODE=ON)
"$cmake_bin" -S "$work/leptonica-1.86.0" -B "$work/leptonica" "${common[@]}" \
  -DBUILD_PROG=OFF -DINSTALL_UTILS=OFF -DENABLE_ZLIB=OFF -DENABLE_PNG=OFF \
  -DENABLE_JPEG=OFF -DENABLE_TIFF=OFF -DENABLE_GIF=OFF -DENABLE_WEBP=OFF -DENABLE_OPENJPEG=OFF
"$cmake_bin" --build "$work/leptonica" --target install --parallel "${WENJIAN_OCR_BUILD_JOBS:-4}"
"$cmake_bin" -S "$work/tesseract-5.5.1" -B "$work/tesseract" "${common[@]}" \
  "-DCMAKE_PREFIX_PATH=$prefix" -DBUILD_TRAINING_TOOLS=OFF -DBUILD_TESTS=OFF \
  -DDISABLED_LEGACY_ENGINE=ON -DGRAPHICS_DISABLED=ON -DENABLE_NATIVE=OFF \
  -DOPENMP_BUILD=OFF -DDISABLE_TIFF=ON -DDISABLE_ARCHIVE=ON -DDISABLE_CURL=ON
"$cmake_bin" --build "$work/tesseract" --target libtesseract --parallel "${WENJIAN_OCR_BUILD_JOBS:-4}"

staging="$(mktemp -d "$ocr_dir/.stage.XXXXXX")"
trap 'rm -rf -- "$staging"' EXIT
mkdir "$staging/models" "$staging/licenses"
clang++ -dynamiclib "-ffile-prefix-map=$work=/src/wenjian/ocr" -mmacosx-version-min=13.0 -install_name '@rpath/libwenjian-ocr.dylib' \
  -Wl,-force_load,"$work/tesseract/libtesseract.a" "$prefix/lib/libleptonica.a" \
  -o "$staging/libwenjian-ocr.dylib"
install -m 644 "$sources/chi_sim.traineddata" "$sources/eng.traineddata" "$staging/models"
install -m 644 "$work/tesseract-5.5.1/LICENSE" "$staging/licenses/Tesseract-and-tessdata-Apache-2.0.txt"
install -m 644 "$work/leptonica-1.86.0/leptonica-license.txt" "$staging/licenses/Leptonica-BSD-2-Clause.txt"
printf '%s\n' "$version" > "$staging/version"
output="$ocr_dir/bundle"
mkdir -p "$output"
install -m 755 "$staging/libwenjian-ocr.dylib" "$output/libwenjian-ocr.dylib"
mkdir -p "$output/models" "$output/licenses"
install -m 644 "$staging/models/"* "$output/models/"
install -m 644 "$staging/licenses/"* "$output/licenses/"
install -m 644 "$staging/version" "$output/version"
printf '%s\n' "$output"
