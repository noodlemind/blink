param([string]$Text)

if ([string]::IsNullOrWhiteSpace($Text)) {
    Write-Error 'blink: note text is required.'
    exit 1
}

$blinkCmd = Get-Command blink -ErrorAction SilentlyContinue
if (-not $blinkCmd) {
    Write-Error 'blink command not found in PATH.'
    exit 1
}

& $blinkCmd '--' '++' $Text
if ($null -ne $LASTEXITCODE) {
    exit $LASTEXITCODE
}
