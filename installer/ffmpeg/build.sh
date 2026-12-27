#!/usr/bin/env bash
# Compila un ffmpeg.exe mínimo (LGPL 2.1+) que solo sabe hacer lo que usa Umbral iPhone:
# decodificar el audio AAC-ELD del iPhone. Se incluye en el instalador y en el ZIP.
#
# Uso: installer/ffmpeg/build.sh <carpeta de salida>
# Requiere: gcc-mingw-w64-x86-64, nasm, make, curl, xz-utils (Ubuntu / Debian / WSL)
set -euo pipefail

VERSION=8.1.2
SHA256=464beb5e7bf0c311e68b45ae2f04e9cc2af88851abb4082231742a74d97b524c
# El mismo archivo oficial, sin modificar, en dos sitios
SOURCES=(
  "https://ffmpeg.org/releases/ffmpeg-$VERSION.tar.xz"
  "http://azure.archive.ubuntu.com/ubuntu/pool/universe/f/ffmpeg/ffmpeg_$VERSION.orig.tar.xz"
)

out=$(realpath -m "${1:?falta la carpeta de salida}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"
cd "$work"

for url in "${SOURCES[@]}"; do
  if curl -fsSL --retry 3 --max-time 180 -o src.tar.xz "$url" && echo "$SHA256  src.tar.xz" | sha256sum -c --quiet; then
    echo "Código fuente: $url"
    break
  fi
  rm -f src.tar.xz
done
[ -f src.tar.xz ] || { echo "No se pudo obtener el código fuente de ffmpeg $VERSION" >&2; exit 1; }
tar xf src.tar.xz
cd "ffmpeg-$VERSION"

./configure \
  --target-os=mingw64 --arch=x86_64 --cross-prefix=x86_64-w64-mingw32- --enable-cross-compile \
  --disable-everything --disable-autodetect --disable-doc --disable-debug --disable-network \
  --disable-ffplay --disable-ffprobe \
  --enable-protocol=pipe --enable-demuxer=flv --enable-decoder=aac \
  --enable-encoder=pcm_s16le --enable-muxer=pcm_s16le --enable-filter=aresample \
  --extra-ldflags=-static
make -j"$(nproc)" ffmpeg.exe
x86_64-w64-mingw32-strip ffmpeg.exe

cp ffmpeg.exe "$out/ffmpeg.exe"
{
  echo "ffmpeg.exe — FFmpeg $VERSION, https://ffmpeg.org"
  echo "Licencia: LGPL 2.1 o posterior (texto completo más abajo). Umbral iPhone lo ejecuta como un"
  echo "programa aparte; puedes reemplazarlo por cualquier otro ffmpeg.exe."
  echo
  echo "Código fuente, sin modificaciones: ${SOURCES[0]}"
  echo "Cómo se compiló: https://github.com/codezxmax/umbral-iphone/blob/main/installer/ffmpeg/build.sh"
  echo
  cat COPYING.LGPLv2.1
} > "$out/ffmpeg-LICENSE.txt"
ls -l "$out"
