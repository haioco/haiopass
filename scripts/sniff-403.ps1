# sniff-403.ps1 — Windows wrapper for sniff-403.py
# Usage: .\sniff-403.ps1 [[--decrypt] [--proxy URL] [--port PORT]] <command>

$ScriptPath = Split-Path -Parent $MyInvocation.MyCommand.Path
$PyScript = Join-Path $ScriptPath "sniff-403.py"

# Check if Python is available
$Python = (Get-Command python -ErrorAction SilentlyContinue).Source
if (-not $Python) {
    $Python = (Get-Command python3 -ErrorAction SilentlyContinue).Source
}
if (-not $Python) {
    Write-Error "Python not found. Install Python from https://python.org"
    exit 1
}

& $Python $PyScript @args
