#Requires -Version 5.1
<#
.SYNOPSIS
    Builds and installs kame-core and the kame CLI for the current Windows user.

.DESCRIPTION
    1. Checks that cargo and git are available.
    2. Builds kame-core and kame-cli in release mode.
    3. Copies kame.exe and kame-core.exe into %USERPROFILE%\.kame\bin.
    4. Prints how to start the server and pair this PC with your Main Host.

    Nothing else is changed: no administrator rights are needed, and PATH, the
    registry and the firewall are left alone. Run it again to update.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\install-windows.ps1
#>
[CmdletBinding()]
param()

# This file is plain ASCII on purpose: Windows PowerShell 5.1 misreads UTF-8
# files that have no byte order mark.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($env:OS -ne 'Windows_NT') {
    throw 'This script is for Windows. Elsewhere, run: cargo build --release -p kame-core -p kame-cli'
}

$Port = 7878
$RepoRoot = Split-Path -Parent $PSScriptRoot
$TargetDir = Join-Path $RepoRoot 'target'
$BinDir = Join-Path $env:USERPROFILE '.kame\bin'
$Binaries = 'kame.exe', 'kame-core.exe'

function Write-Step([string]$Text) {
    Write-Host ''
    Write-Host "==> $Text" -ForegroundColor Cyan
}

# Stops with a hint if a program is missing.
function Assert-Command([string]$Name, [string]$Hint) {
    if (-not (Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue)) {
        throw "'$Name' was not found. $Hint"
    }
}

# A path as a PowerShell literal, so that the printed commands can be pasted as they are.
function ConvertTo-Literal([string]$Text) {
    "'" + $Text.Replace("'", "''") + "'"
}

# This PC's Tailscale IPv4 address, or $null without a working Tailscale.
function Get-TailscaleIp {
    $program = Get-Command 'tailscale' -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty Source
    if (-not $program) {
        # The usual location, in case PATH was not refreshed since it was installed.
        $program = Join-Path $env:ProgramFiles 'Tailscale\tailscale.exe'
        if (-not (Test-Path -LiteralPath $program)) { return $null }
    }
    # Windows PowerShell turns redirected stderr into errors, which must not end the script.
    $ErrorActionPreference = 'Continue'
    $output = & $program ip -4 2>$null
    if ($LASTEXITCODE -ne 0) { return $null }
    $output | Where-Object { $_ -match '^\d{1,3}(\.\d{1,3}){3}$' } | Select-Object -First 1
}

# ---- Prerequisites ----

Write-Step 'Checking prerequisites'
Assert-Command 'cargo' 'Install Rust from https://rustup.rs and open a new terminal.'
Assert-Command 'git' 'Install Git from https://git-scm.com/download/win and open a new terminal.'

# Windows cannot replace a program that is running, so find out before the long build.
$installed = $Binaries | ForEach-Object { Join-Path $BinDir $_ }
$running = @(Get-Process -Name 'kame', 'kame-core' -ErrorAction SilentlyContinue |
    Where-Object { $installed -contains $_.Path })
if ($running.Count -gt 0) {
    $names = ($running | ForEach-Object { "$($_.ProcessName) (PID $($_.Id))" }) -join ', '
    throw "Still running: $names. Stop it (Ctrl+C in its window) and run this script again."
}

# ---- Build ----

Write-Step 'Building kame-core and kame-cli (the first build takes several minutes)'
Push-Location $RepoRoot
try {
    # The target directory is given so that CARGO_TARGET_DIR cannot move the result.
    & cargo build --release -p kame-core -p kame-cli --target-dir $TargetDir
    if ($LASTEXITCODE -ne 0) {
        throw ('cargo build failed. If the linker (link.exe) is missing, install the "Desktop ' +
            'development with C++" workload of Visual Studio Build Tools. If Rust is too old, ' +
            'run: rustup update')
    }
}
finally {
    Pop-Location
}

# ---- Install ----

Write-Step "Installing into $BinDir"
New-Item -ItemType Directory -Path $BinDir -Force | Out-Null
foreach ($name in $Binaries) {
    Copy-Item -LiteralPath (Join-Path $TargetDir "release\$name") -Destination $BinDir -Force
    Write-Host "    $name"
}

# ---- Next steps ----

$coreExe = ConvertTo-Literal (Join-Path $BinDir 'kame-core.exe')
$kameExe = ConvertTo-Literal (Join-Path $BinDir 'kame.exe')
$ip = Get-TailscaleIp
$address = if ($ip) { "${ip}:$Port" } else { "<tailscale-ip>:$Port" }

$onPath = ($env:Path -split ';' | ForEach-Object { $_.TrimEnd('\') }) -contains $BinDir
if (-not $onPath) {
    Write-Step 'Optional: add kame to PATH'
    Write-Host @"
For this terminal only:

    `$env:Path += ';' + $(ConvertTo-Literal $BinDir)

Permanently: press Win+R, run the command below, then edit "Path" under
"User variables" and add $BinDir

    rundll32 sysdm.cpl,EditEnvironmentVariables
"@
}

Write-Step '1. Start the server (keep this window open)'
if (-not $ip) {
    Write-Warning ('No Tailscale address was found. Install Tailscale from ' +
        'https://tailscale.com/download/windows, sign in, and use the address that ' +
        '"tailscale ip -4" prints in place of <tailscale-ip>.')
}
Write-Host @"
    `$env:KAME_BIND = '$address'
    `$env:KAME_PERMISSION_MODE = 'auto_approve'
    & $coreExe

auto_approve lets the AI CLIs on this PC use every tool without asking, also for
requests that come from other servers or Discord. Leave that line out to allow
only the safe default tools.

If Windows Firewall asks, allow kame-core. If the Main Host still cannot connect,
run this once in an administrator PowerShell. It only admits Tailscale addresses:

    New-NetFirewallRule -DisplayName 'kame-core' -Direction Inbound -Action Allow ``
        -Protocol TCP -LocalPort $Port -RemoteAddress 100.64.0.0/10 ``
        -Program $coreExe
"@

Write-Step '2. Pair this PC with the MacBook Hub'
# The server only listens on the Tailscale address, while the CLI looks on
# 127.0.0.1 by default, so it has to be told where the server is.
Write-Host @"
In a second PowerShell window, while the server is running:

    & $kameExe --server 'http://$address' pair

Copy the whole kame://pair?... code into the kame-shell app on the MacBook, in the
pairing code field for adding a server. The code contains the API token of this
PC, so treat it like a password.
"@
Write-Host ''
Write-Host 'Done.' -ForegroundColor Green
