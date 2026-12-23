<#
.SYNOPSIS
Installs Private Home Hub for the current Windows user, or updates it. No administrator needed.

.DESCRIPTION
Builds the app and the hub from this folder, puts them in %LOCALAPPDATA%\Programs\PrivateHomeHub, adds the app to the
Start menu, and starts the hub whenever you sign in to Windows. An update leaves that the way it is set in the app. The
data of the hub is somewhere else and stays as it is.

.PARAMETER AppOnly
For a computer that uses a hub that runs on another one.

.PARAMETER NoAutomaticStart
The hub does not start with Windows. "Start the hub" in the Start menu starts it. The automatic start can be switched on
later in the app, under Settings, Your home.

.PARAMETER Remove
Takes the programs away again. The data stays in %LOCALAPPDATA%\PrivateHomeHub.
#>
param([switch]$AppOnly, [switch]$NoAutomaticStart, [switch]$Remove)

$ErrorActionPreference = 'Stop'
$programs = Join-Path $env:LOCALAPPDATA 'Programs\PrivateHomeHub'
$startMenu = [Environment]::GetFolderPath('Programs')
$appShortcut = Join-Path $startMenu 'Private Home Hub.lnk'
$hubShortcut = Join-Path $startMenu 'Private Home Hub - Start the hub.lnk'
$server = Join-Path $programs 'homehub-server.exe'
$isUpdate = Test-Path $server

function Invoke-Program([string]$path, [string[]]$arguments) {
    & $path @arguments
    if ($LASTEXITCODE -ne 0) { throw "$path $arguments failed" }
}

function New-Shortcut([string]$path, [string]$program, [string]$description) {
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($path)
    $link.TargetPath = Join-Path $programs $program
    $link.WorkingDirectory = $programs
    $link.Description = $description
    $link.Save()
}

if (-not $Remove) {
    $names = if ($AppOnly) { @('homehub') } else { @('homehub', 'homehub-server', 'homehub-background') }
    $repository = Split-Path $PSScriptRoot
    Push-Location $repository
    try { Invoke-Program 'cargo' (@('build', '--release') + ($names | ForEach-Object { '--bin', $_ })) }
    finally { Pop-Location }
}

# Programs that run cannot be replaced. The app is asked to close completely, and the hub finishes what it is doing.
$running = Get-Process 'homehub' -ErrorAction SilentlyContinue | Where-Object Path -Like "$programs\*"
if ($running) {
    $asks = if ($Remove) { $programs } else { Join-Path $repository 'target\release' }
    Start-Process (Join-Path $asks 'homehub.exe') '--quit' -Wait
    # One that is too old to understand it, or that hangs.
    $running | ForEach-Object { if (-not $_.WaitForExit(5000)) { $_.Kill(); $_.WaitForExit() } }
}
if (Test-Path $server) {
    Invoke-Program $server @('stop')
    Get-Process 'homehub-background' -ErrorAction SilentlyContinue | Where-Object Path -Like "$programs\*" |
        Wait-Process -Timeout 30
}

if ($Remove) {
    if (Test-Path $server) { Invoke-Program $server @('start-by-itself', 'off') }
    # The app, if somebody switched that on in Settings.
    foreach ($place in 'Run', 'Explorer\StartupApproved\Run') {
        $key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\$place"
        Remove-ItemProperty $key 'Private Home Hub' -ErrorAction SilentlyContinue
    }
    Remove-Item $appShortcut, $hubShortcut -ErrorAction SilentlyContinue
    if (Test-Path $programs) { Remove-Item $programs -Recurse }
    Write-Host 'Private Home Hub is gone. Its data is still in' (Join-Path $env:LOCALAPPDATA 'PrivateHomeHub')
    return
}

New-Item $programs -ItemType Directory -Force | Out-Null
foreach ($name in $names) { Copy-Item (Join-Path $repository "target\release\$name.exe") $programs -Force }

New-Shortcut $appShortcut 'homehub.exe' 'Your home, on your own computer'

if (-not $AppOnly) {
    New-Shortcut $hubShortcut 'homehub-background.exe' 'Starts the hub of your home, without a window'
    if ($NoAutomaticStart) { Invoke-Program $server @('start-by-itself', 'off') }
    elseif (-not $isUpdate) { Invoke-Program $server @('start-by-itself', 'on') }
    Start-Process (Join-Path $programs 'homehub-background.exe')
}
Start-Process (Join-Path $programs 'homehub.exe')
Write-Host 'Private Home Hub is in your Start menu.'
