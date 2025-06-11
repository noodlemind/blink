param([string]$Text)

$blinkCmd = Get-Command blink -ErrorAction SilentlyContinue
if (-not $blinkCmd) {
    Write-Error 'blink command not found in PATH.'
    exit 1
}

& $blinkCmd.Path '++' "$Text"
