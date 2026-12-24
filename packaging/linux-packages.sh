#!/bin/sh
# Makes the .deb and .rpm files from the Linux release archives.
# Usage: linux-packages.sh <folder with the archives> <version> <output folder>; needs nfpm (NFPM names it).
set -eu

[ $# -eq 3 ] || {
  echo "usage: $0 <archives> <version> <out>" >&2
  exit 2
}
archives=$1
export VERSION="$2"
out=$3
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

for pair in amd64:x86_64 arm64:aarch64; do
  export ARCH="${pair%:*}"
  set -- "$archives"/hsrcpay-*-"${pair#*:}"-unknown-linux-musl.tar.gz
  if [ $# -ne 1 ] || [ ! -f "$1" ]; then
    echo "error: expected one ${pair#*:} Linux archive in $archives" >&2
    exit 1
  fi
  export STAGE="$work/$ARCH"
  mkdir -p "$STAGE"
  tar -xzf "$1" -C "$STAGE" --strip-components=1
  for packager in deb rpm; do
    "${NFPM:-nfpm}" package --config "$here/nfpm.yaml" --packager "$packager" --target "$out/"
  done
done
