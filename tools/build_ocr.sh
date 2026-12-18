#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
LEPT=1.85.0
TESS=5.5.1
OUT="$PWD/vendor/ocr"
WORK="${TMPDIR:-/tmp}/slf-ocr-build"
rm -rf "$WORK"
mkdir -p "$WORK" "$OUT/bin" "$OUT/tessdata" "$OUT/licenses"
cd "$WORK"
curl -sfL -o leptonica.tar.gz "https://github.com/DanBloomberg/leptonica/releases/download/$LEPT/leptonica-$LEPT.tar.gz"
curl -sfL -o tesseract.tar.gz "https://github.com/tesseract-ocr/tesseract/archive/refs/tags/$TESS.tar.gz"
tar xzf leptonica.tar.gz
tar xzf tesseract.tar.gz
export MACOSX_DEPLOYMENT_TARGET=14.0
MAP="-ffile-prefix-map=$WORK=/ocr"
cmake -S "leptonica-$LEPT" -B lept-build -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_FLAGS="$MAP" -DCMAKE_CXX_FLAGS="$MAP" -DBUILD_SHARED_LIBS=OFF -DBUILD_PROG=OFF \
  -DENABLE_ZLIB=OFF -DENABLE_PNG=OFF -DENABLE_GIF=OFF -DENABLE_JPEG=OFF -DENABLE_TIFF=OFF -DENABLE_WEBP=OFF -DENABLE_OPENJPEG=OFF \
  -DCMAKE_IGNORE_PREFIX_PATH=/opt/homebrew -DCMAKE_INSTALL_PREFIX="$WORK/prefix" -DCMAKE_OSX_ARCHITECTURES=arm64
cmake --build lept-build -j 8
cmake --install lept-build
cmake -S "tesseract-$TESS" -B tess-build -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_FLAGS="$MAP" -DCMAKE_CXX_FLAGS="$MAP" -DBUILD_SHARED_LIBS=OFF -DBUILD_TRAINING_TOOLS=OFF -DBUILD_TESTS=OFF \
  -DOPENMP_BUILD=OFF -DGRAPHICS_DISABLED=ON -DDISABLED_LEGACY_ENGINE=ON -DENABLE_NATIVE=OFF -DDISABLE_TIFF=ON -DDISABLE_ARCHIVE=ON -DDISABLE_CURL=ON \
  -DCMAKE_IGNORE_PREFIX_PATH=/opt/homebrew -DCMAKE_PREFIX_PATH="$WORK/prefix" -DLeptonica_DIR="$WORK/prefix/lib/cmake/leptonica" -DCMAKE_OSX_ARCHITECTURES=arm64
cmake --build tess-build -j 8
cp tess-build/bin/tesseract "$OUT/bin/tesseract"
cp "tesseract-$TESS/LICENSE" "$OUT/licenses/tesseract-LICENSE.txt"
cp "leptonica-$LEPT/leptonica-license.txt" "$OUT/licenses/leptonica-LICENSE.txt"
curl -sfL -o "$OUT/licenses/tessdata_best-LICENSE.txt" https://raw.githubusercontent.com/tesseract-ocr/tessdata_best/main/LICENSE
for lang in isl fao; do
  [ -f "$OUT/tessdata/$lang.traineddata" ] || curl -sfL -o "$OUT/tessdata/$lang.traineddata" "https://raw.githubusercontent.com/tesseract-ocr/tessdata_best/main/$lang.traineddata"
done
[ -f "$OUT/tessdata/Latin.traineddata" ] || curl -sfL -o "$OUT/tessdata/Latin.traineddata" https://raw.githubusercontent.com/tesseract-ocr/tessdata_best/main/script/Latin.traineddata
otool -L "$OUT/bin/tesseract"
