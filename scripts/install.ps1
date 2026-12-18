#Requires -Version 5.1
<#
.SYNOPSIS
    Installs the kame-shell server (kame-core) and the kame CLI on Windows from
    the latest GitHub release, and starts the server at every logon.

.DESCRIPTION
    irm https://raw.githubusercontent.com/turtle5996/kame-shell/main/scripts/install.ps1 | iex

    For PCs that only serve other machines. A PC with the kame-shell app does
    not need this: the app contains a server.

    1. Downloads kame-server-windows-x86_64.zip and checks it against SHA256SUMS.
    2. Puts kame-core.exe and kame.exe into %USERPROFILE%\.kame\bin.
    3. Registers the scheduled task KameCoreAtLogon and starts it.
    4. Prints the pairing code to paste into the app.

    No administrator rights are needed. Run it again to reinstall; afterwards the
    server updates itself from the app's update button.
    Options, as environment variables: KAME_BIND (address:port to listen on,
    default: this PC's Tailscale address), KAME_VERSION (a tag such as v0.2.0).
#>

# Plain ASCII on purpose: Windows PowerShell 5.1 misreads UTF-8 without a BOM.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # makes Invoke-WebRequest much faster
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Repo = if ($env:KAME_UPDATE_REPO) { $env:KAME_UPDATE_REPO } else { 'turtle5996/kame-shell' }
$Port = 7878
$BinDir = Join-Path $env:USERPROFILE '.kame\bin'
$Task = 'KameCoreAtLogon'
$Archive = 'kame-server-windows-x86_64.zip'

function Write-Step([string]$Text) {
    Write-Host ''
    Write-Host "==> $Text" -ForegroundColor Cyan
}

# This PC's Tailscale IPv4 address, or $null without a working Tailscale.
function Get-TailscaleIp {
    $program = Get-Command 'tailscale' -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty Source
    if (-not $program) {
        $program = Join-Path $env:ProgramFiles 'Tailscale\tailscale.exe'
        if (-not (Test-Path -LiteralPath $program)) { return $null }
    }
    $ErrorActionPreference = 'Continue'
    $output = & $program ip -4 2>$null
    if ($LASTEXITCODE -ne 0) { return $null }
    $output | Where-Object { $_ -match '^\d{1,3}(\.\d{1,3}){3}$' } | Select-Object -First 1
}

if ($env:OS -ne 'Windows_NT') { throw 'This script is for Windows. Elsewhere, use scripts/install.sh.' }

# ---- Download and check ----

$base = if ($env:KAME_VERSION) {
    "https://github.com/$Repo/releases/download/$($env:KAME_VERSION)"
} else {
    "https://github.com/$Repo/releases/latest/download"
}
$work = Join-Path ([IO.Path]::GetTempPath()) ("kame-install-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $work | Out-Null
try {
    Write-Step "Downloading $Archive"
    Invoke-WebRequest "$base/$Archive" -OutFile (Join-Path $work $Archive) -UseBasicParsing
    Invoke-WebRequest "$base/SHA256SUMS" -OutFile (Join-Path $work 'SHA256SUMS') -UseBasicParsing
    $line = Get-Content (Join-Path $work 'SHA256SUMS') |
        Where-Object { ($_ -split '\s+')[1] -in @($Archive, "*$Archive") } | Select-Object -First 1
    if (-not $line) { throw "The release has no checksum for $Archive." }
    $expected = ($line -split '\s+')[0].ToLower()
    $actual = (Get-FileHash (Join-Path $work $Archive) -Algorithm SHA256).Hash.ToLower()
    if ($actual -ne $expected) { throw 'Checksum mismatch: the download is damaged.' }
    Expand-Archive (Join-Path $work $Archive) -DestinationPath (Join-Path $work 'x') -Force

    # ---- Install ----

    Write-Step "Installing into $BinDir"
    Stop-ScheduledTask -TaskName $Task -ErrorAction SilentlyContinue
    Get-Process -Name 'kame-core' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -like "$BinDir\*" } | Stop-Process -Force
    Start-Sleep -Seconds 1
    New-Item -ItemType Directory -Path $BinDir -Force | Out-Null
    foreach ($name in 'kame-core.exe', 'kame.exe') {
        $target = Join-Path $BinDir $name
        # A running program can be moved aside, but not overwritten.
        if (Test-Path -LiteralPath $target) {
            Remove-Item -LiteralPath "$target.old" -Force -ErrorAction SilentlyContinue
            Move-Item -LiteralPath $target -Destination "$target.old" -Force
        }
        Copy-Item -LiteralPath (Join-Path $work "x\$name") -Destination $target
        Write-Host "    $target"
    }
}
finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

# ---- Where to listen ----

$bind = $env:KAME_BIND
if (-not $bind) {
    $ip = Get-TailscaleIp
    if ($ip) {
        $bind = "${ip}:$Port"
    } else {
        $bind = "127.0.0.1:$Port"
        Write-Warning ('No Tailscale address was found, so only this PC can connect. Install ' +
            'Tailscale from https://tailscale.com/download/windows and run this again.')
    }
}
$url = "http://$bind"

# ---- Start at logon ----

Write-Step "Starting it at every logon (scheduled task $Task)"
$core = Join-Path $BinDir 'kame-core.exe'
# Without a window: kame-core is a console program.
$command = "& '$($core.Replace("'", "''"))' --bind $bind"
$action = New-ScheduledTaskAction -Execute 'powershell.exe' `
    -Argument "-NoProfile -WindowStyle Hidden -Command `"$command`"" -WorkingDirectory $env:USERPROFILE
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
$settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) `
    -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1) -AllowStartIfOnBatteries `
    -DontStopIfGoingOnBatteries -MultipleInstances IgnoreNew
Register-ScheduledTask -TaskName $Task -Action $action -Trigger $trigger -Settings $settings `
    -Description 'kame-shell server' -Force | Out-Null
Start-ScheduledTask -TaskName $Task

# ---- Pair ----

$kame = Join-Path $BinDir 'kame.exe'
Write-Host -NoNewline 'Waiting for the server'
$code = $null
for ($i = 0; $i -lt 30 -and -not $code; $i++) {
    Start-Sleep -Seconds 1
    Write-Host -NoNewline '.'
    $ErrorActionPreference = 'Continue'
    $code = & $kame --server $url pair 2>$null
    if ($LASTEXITCODE -ne 0) { $code = $null }
    $ErrorActionPreference = 'Stop'
}
Write-Host ''
if (-not $code) { throw "The server did not start. Try: & '$core' --bind $bind" }

Write-Step 'Pairing code (paste it into the app: Settings > Servers > add a server)'
Write-Host 'It contains this PC''s API token: treat it like a password.'
Write-Host ''
Write-Host $code
Write-Host ''
Write-Host @"
If another machine cannot connect, allow the port once in an administrator
PowerShell. It only admits Tailscale addresses:

    New-NetFirewallRule -DisplayName 'kame-core' -Direction Inbound -Action Allow ``
        -Protocol TCP -LocalPort $Port -RemoteAddress 100.64.0.0/10 -Program '$core'
"@
Write-Host "Done. Server: $url" -ForegroundColor Green
