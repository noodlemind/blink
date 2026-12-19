#!/usr/bin/env sh
# Install a Blink release binary from github.com/noodlemind/blink.
# Override the destination with BLINK_INSTALL_DIR (default: ~/.local/bin).
# Pin a release with BLINK_VERSION (default: latest), for example v0.13.0.
# Set BLINK_SKIP_CHECKSUM=1 only if you explicitly wish to bypass SHA-256 verification.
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
  base_url="https://github.com/${repo}/releases/latest/download"
else
  base_url="https://github.com/${repo}/releases/download/${version}"
fi
url="${base_url}/${asset}"
sums_url="${base_url}/SHA256SUMS.txt"

download() {
  out_file="$1"
  target_url="$2"
  if command -v curl >/dev/null 2>&1; then
    curl -fL --retry 3 -o "$out_file" "$target_url"
  elif command -v wget >/dev/null 2>&1; then
    wget -O "$out_file" "$target_url"
  else
    echo "blink: curl or wget is required" >&2
    exit 1
  fi
}

compute_sha256() {
  file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print tolower($1)}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$file" | awk '{print tolower($1)}'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$file" | awk '{print tolower($NF)}'
  else
    return 1
  fi
}

mkdir -p "$dest_dir"
dest="$dest_dir/blink"
tmp=""
sums_tmp=""
cleanup() {
  rm -f "${tmp:-}" "${sums_tmp:-}"
}
trap cleanup EXIT INT TERM HUP
tmp=$(mktemp "${dest}.XXXXXX")
sums_tmp=$(mktemp "${dest}.sums.XXXXXX")

download "$tmp" "$url"

if [ "${BLINK_SKIP_CHECKSUM:-0}" != "1" ]; then
  if ! download "$sums_tmp" "$sums_url"; then
    echo "blink: failed to download SHA256SUMS.txt from $sums_url (set BLINK_SKIP_CHECKSUM=1 to bypass)" >&2
    exit 1
  fi
  expected=$(awk -v asset="$asset" '
    {
      gsub(/\r/, "")
      name = $2
      sub(/^[*]/, "", name)
      sub(/^\.\//, "", name)
      if (name == asset) {
        print tolower($1)
        exit
      }
    }
  ' "$sums_tmp")
  if [ -z "$expected" ]; then
    echo "blink: SHA256SUMS.txt does not contain an entry for $asset" >&2
    exit 1
  fi
  if ! actual=$(compute_sha256 "$tmp"); then
    echo "blink: sha256sum, shasum, or openssl is required to verify download checksum" >&2
    exit 1
  fi
  if [ "$actual" != "$expected" ]; then
    echo "blink: SHA-256 checksum mismatch for $asset (expected $expected, got $actual)" >&2
    exit 1
  fi
fi

rm -f "$sums_tmp"
chmod 0755 "$tmp"
if command -v xattr >/dev/null 2>&1; then
  xattr -d com.apple.quarantine "$tmp" 2>/dev/null || true
fi
mv "$tmp" "$dest"
tmp=""
sums_tmp=""
trap - EXIT INT TERM HUP

echo "installed $dest"
case ":${PATH:-}:" in
  *":$dest_dir:"*) ;;
  *) echo "blink: add $dest_dir to PATH if blink is not found" ;;
esac
