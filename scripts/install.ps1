# Install a Blink release binary from github.com/noodlemind/blink.
# Override the destination with BLINK_INSTALL_DIR (default: %LOCALAPPDATA%\blink).
# Pin a release with BLINK_VERSION (default: latest), for example v0.8.0.
$ErrorActionPreference = 'Stop'
try {
  [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
} catch {
}

$repo = 'noodlemind/blink'
$asset = 'blink-windows-x86_64.exe'
$version = if ($env:BLINK_VERSION) { $env:BLINK_VERSION } else { 'latest' }
if ($version -eq 'latest') {
  $url = "https://github.com/$repo/releases/latest/download/$asset"
} else {
  $url = "https://github.com/$repo/releases/download/$version/$asset"
}

$destDir = if ($env:BLINK_INSTALL_DIR) { $env:BLINK_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'blink' }
New-Item -ItemType Directory -Force -Path $destDir | Out-Null
$dest = Join-Path $destDir 'blink.exe'
$tmp = "$dest.download"

Invoke-WebRequest -Uri $url -OutFile $tmp -UseBasicParsing
Move-Item -Force $tmp $dest
Write-Host "installed $dest"
Write-Host "blink: add $destDir to PATH if blink is not found"
