#!/usr/bin/env sh
# Install a Blink release binary from github.com/noodlemind/blink.
# Override the destination with BLINK_INSTALL_DIR (default: ~/.local/bin).
# Pin a release with BLINK_VERSION (default: latest), for example v0.8.0.
set -eu

repo="noodlemind/blink"
version="${BLINK_VERSION:-latest}"
dest_dir="${BLINK_INSTALL_DIR:-${HOME:-}/.local/bin}"

if [ -z "${HOME:-}" ] && [ -z "${BLINK_INSTALL_DIR:-}" ]; then
  echo "blink: HOME is unset; set BLINK_INSTALL_DIR" >&2
  exit 1
fi

os=$(uname -s)
machine=$(uname -m)
case "$os-$machine" in
  Darwin-arm64|Darwin-aarch64) asset="blink-macos-arm64" ;;
  Darwin-x86_64) asset="blink-macos-x86_64" ;;
  Linux-x86_64|Linux-amd64) asset="blink-linux-x86_64" ;;
  *)
    echo "blink: no release binary for $os $machine" >&2
    echo "blink: supported assets: blink-macos-arm64, blink-macos-x86_64, blink-linux-x86_64" >&2
    exit 1
    ;;
esac

if [ "$version" = "latest" ]; then
  url="https://github.com/${repo}/releases/latest/download/${asset}"
else
  url="https://github.com/${repo}/releases/download/${version}/${asset}"
fi

mkdir -p "$dest_dir"
dest="$dest_dir/blink"
tmp=$(mktemp "${dest}.XXXXXX")
cleanup() {
  rm -f "$tmp"
}
trap cleanup EXIT

if command -v curl >/dev/null 2>&1; then
  curl -fL --retry 3 -o "$tmp" "$url"
elif command -v wget >/dev/null 2>&1; then
  wget -O "$tmp" "$url"
else
  echo "blink: curl or wget is required" >&2
  exit 1
fi

chmod +x "$tmp"
if command -v xattr >/dev/null 2>&1; then
  xattr -d com.apple.quarantine "$tmp" 2>/dev/null || true
fi
mv "$tmp" "$dest"
trap - EXIT

echo "installed $dest"
case ":${PATH:-}:" in
  *":$dest_dir:"*) ;;
  *) echo "blink: add $dest_dir to PATH if blink is not found" ;;
esac
