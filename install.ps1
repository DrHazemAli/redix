# Redix installer for Windows.
#
#   irm https://raw.githubusercontent.com/DrHazemAli/redix/main/install.ps1 | iex
#
# Redix runs on Linux and macOS. On Windows it runs inside WSL, so this script
# makes sure WSL is present and then runs the same install.sh used everywhere else.
$ErrorActionPreference = 'Stop'

$url = 'https://raw.githubusercontent.com/DrHazemAli/redix/main/install.sh'

if (-not (Get-Command wsl.exe -ErrorAction SilentlyContinue)) {
    Write-Host 'WSL is required. Install it from an elevated PowerShell with:' -ForegroundColor Yellow
    Write-Host '    wsl --install -d Ubuntu'
    Write-Host 'Restart Windows, open Ubuntu once to create a user, then run this installer again.'
    exit 1
}

$distros = (wsl.exe --list --quiet) -replace "`0", '' | Where-Object { $_.Trim() }
if (-not $distros) {
    Write-Host 'No WSL distribution found. Install one with:' -ForegroundColor Yellow
    Write-Host '    wsl --install -d Ubuntu'
    exit 1
}

Write-Host '==> Installing Redix inside WSL' -ForegroundColor Green
wsl.exe -- sh -c "curl -fsSL $url | sh"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host ''
Write-Host 'Start Redix:  wsl ~/.local/bin/rr-node --journal ~/.redix/data.rrj'
Write-Host 'Connect from Windows on 127.0.0.1:6380 (WSL forwards localhost).'
