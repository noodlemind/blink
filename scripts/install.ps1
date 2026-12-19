# Install a Blink release binary from github.com/noodlemind/blink.
# Override the destination with BLINK_INSTALL_DIR (default: %LOCALAPPDATA%\blink).
# Pin a release with BLINK_VERSION (default: latest), for example v0.13.0.
# Set BLINK_SKIP_CHECKSUM=1 only if you explicitly wish to bypass SHA-256 verification.
$ErrorActionPreference = 'Stop'
try {
  [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch {
}

$repo = 'noodlemind/blink'
$asset = 'blink-windows-x86_64.exe'
$version = if ($env:BLINK_VERSION) { $env:BLINK_VERSION } else { 'latest' }
$baseUrl = if ($version -eq 'latest') {
  "https://github.com/$repo/releases/latest/download"
} else {
  "https://github.com/$repo/releases/download/$version"
}
$url = "$baseUrl/$asset"
$sumsUrl = "$baseUrl/SHA256SUMS.txt"

if (-not $env:BLINK_INSTALL_DIR -and -not $env:LOCALAPPDATA) {
  throw 'LOCALAPPDATA is unset; set BLINK_INSTALL_DIR'
}
$destDir = if ($env:BLINK_INSTALL_DIR) { $env:BLINK_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'blink' }
New-Item -ItemType Directory -Force -Path $destDir | Out-Null
$dest = Join-Path $destDir 'blink.exe'
$runId = [guid]::NewGuid().ToString('N')
$tmp = "$dest.$runId.download"
$sumsTmp = "$dest.$runId.SHA256SUMS.txt"

try {
  Invoke-WebRequest -Uri $url -OutFile $tmp -UseBasicParsing

  if ($env:BLINK_SKIP_CHECKSUM -ne '1') {
    Invoke-WebRequest -Uri $sumsUrl -OutFile $sumsTmp -UseBasicParsing
    $expected = $null
    foreach ($line in Get-Content -Path $sumsTmp) {
      if ($line -match '^\s*([0-9a-fA-F]{64})\s+\*?\.?/?(.+?)\s*$') {
        $entryName = $Matches[2].TrimStart('*', '.', '/')
        if ($entryName -eq $asset) {
          $expected = $Matches[1].ToLowerInvariant()
          break
        }
      }
    }
    if (-not $expected) {
      throw "SHA256SUMS.txt does not contain an entry for $asset"
    }
    $actual = (Get-FileHash -Path $tmp -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
      throw "SHA-256 checksum mismatch for $asset (expected $expected, got $actual)"
    }
  }

  Move-Item -Force $tmp $dest
} finally {
  if (Test-Path $sumsTmp) { Remove-Item -Force $sumsTmp -ErrorAction SilentlyContinue }
  if (Test-Path $tmp) { Remove-Item -Force $tmp -ErrorAction SilentlyContinue }
}

Write-Host "installed $dest"
$pathEntries = ($env:PATH -split ';') | ForEach-Object { $_.Trim().TrimEnd('\') } | Where-Object { $_ }
$normalizedDest = $destDir.TrimEnd('\')
if ($pathEntries -notcontains $normalizedDest) {
  Write-Host "blink: add $destDir to PATH if blink is not found"
}
