#!/bin/sh
# Installs hsrcpay (and its short name hpy) on macOS or Linux from the GitHub releases of hsrcpay/cli.
# The whole script is read before anything runs, so a cut download does nothing.
set -eu

usage() {
  cat <<'USAGE'
Usage: install.sh [--version X.Y.Z] [--dir FOLDER]

  --version  the version to install (default: the latest release)
  --dir      where to put hsrcpay and hpy (default: ~/.local/bin)
USAGE
}

say() {
  printf '%s\n' "$*"
}

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

download() {
  if command -v curl >/dev/null 2>&1; then
    # https alone, also after a redirect; file is for the tests.
    curl --proto '=https,file' --tlsv1.2 -fsSL --retry 3 -o "$2" "$1" || die "cannot download $1"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$2" "$1" || die "cannot download $1"
  else
    die "curl or wget is needed"
  fi
}

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d ' ' -f 1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d ' ' -f 1
  else
    die "sha256sum or shasum is needed"
  fi
}

target() {
  os=$(uname -s)
  cpu=$(uname -m)
  case "$cpu" in
    x86_64 | amd64) cpu=x86_64 ;;
    arm64 | aarch64) cpu=aarch64 ;;
    *) die "no binary for the processor $cpu" ;;
  esac
  case "$os" in
    Linux) say "$cpu-unknown-linux-musl" ;;
    Darwin)
      # A shell running under Rosetta reports x86_64 on an Apple processor.
      if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then cpu=aarch64; fi
      say "$cpu-apple-darwin"
      ;;
    *) die "no binary for $os; on Windows see https://github.com/hsrcpay/cli#install" ;;
  esac
}

main() {
  version=""
  dir=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --version)
        [ $# -ge 2 ] || die "--version needs a value"
        version=${2#v}
        shift 2
        ;;
      --dir)
        [ $# -ge 2 ] || die "--dir needs a value"
        dir=$2
        shift 2
        ;;
      -h | --help)
        usage
        return 0
        ;;
      *) die "unknown argument $1 (see --help)" ;;
    esac
  done
  if [ -z "$dir" ]; then
    [ -n "${HOME:-}" ] || die "HOME is not set; name a folder with --dir"
    dir=$HOME/.local/bin
  fi
  # HSRCPAY_INSTALL_BASE_URL is for the tests of this script: it replaces the address of the releases.
  releases=${HSRCPAY_INSTALL_BASE_URL:-https://github.com/hsrcpay/cli/releases}

  platform=$(target)
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  trap 'exit 1' HUP INT TERM

  if [ -n "$version" ]; then
    download "$releases/download/v$version/SHA256SUMS" "$work/SHA256SUMS"
  else
    download "$releases/latest/download/SHA256SUMS" "$work/SHA256SUMS"
  fi
  # A line is "<hash>  <file name>"; the file name carries the version.
  line=$(grep -E "^[0-9a-f]{64}  hsrcpay-v[0-9A-Za-z.+-]+-$platform\.tar\.gz\$" "$work/SHA256SUMS") ||
    die "this release has no binary for $platform"
  expected=${line%% *}
  name=${line##* }
  if [ -z "$version" ]; then
    version=${name#hsrcpay-v}
    version=${version%-"$platform".tar.gz}
  fi
  [ "$name" = "hsrcpay-v$version-$platform.tar.gz" ] || die "SHA256SUMS is not for version $version"

  download "$releases/download/v$version/$name" "$work/$name"
  [ "$(sha256 "$work/$name")" = "$expected" ] || die "the checksum of $name does not match; nothing was installed"
  tar -xzf "$work/$name" -C "$work"
  binary=$work/${name%.tar.gz}/hsrcpay
  [ -f "$binary" ] || die "$name holds no hsrcpay"

  mkdir -p "$dir"
  # A full path, for the line that extends PATH.
  dir=$(CDPATH='' cd -- "$dir" && pwd)
  # Move into place, so that a running copy is not overwritten.
  cp "$binary" "$dir/.hsrcpay.$$"
  chmod 755 "$dir/.hsrcpay.$$"
  mv -f "$dir/.hsrcpay.$$" "$dir/hsrcpay"
  say "Installed hsrcpay $version to $dir/hsrcpay"

  # hpy is a link to hsrcpay. Another program of that name is left alone.
  if { [ -e "$dir/hpy" ] || [ -L "$dir/hpy" ]; } && [ "$(readlink "$dir/hpy" || true)" != hsrcpay ]; then
    say "Left $dir/hpy as it is: it is not from this script."
  else
    ln -sf hsrcpay "$dir/hpy"
    say "Installed the short name $dir/hpy"
  fi

  case ":${PATH:-}:" in
    *":$dir:"*) ;;
    *)
      say ""
      say "$dir is not in your PATH. Add this line to your shell profile:"
      say "  export PATH=\"$dir:\$PATH\""
      ;;
  esac
}

{ main "$@"; }
