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
The hub does not start with Windows. It can be switched on later in the app, under Settings, Your home.

.PARAMETER Remove
Takes the programs away again. The data stays in %LOCALAPPDATA%\PrivateHomeHub.
#>
param([switch]$AppOnly, [switch]$NoAutomaticStart, [switch]$Remove)

$ErrorActionPreference = 'Stop'
$programs = Join-Path $env:LOCALAPPDATA 'Programs\PrivateHomeHub'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Private Home Hub.lnk'
$server = Join-Path $programs 'homehub-server.exe'
$isUpdate = Test-Path $server

function Invoke-Program([string]$path, [string[]]$arguments) {
    & $path @arguments
    if ($LASTEXITCODE -ne 0) { throw "$path $arguments failed" }
}

if (-not $Remove) {
    $names = if ($AppOnly) { @('homehub') } else { @('homehub', 'homehub-server', 'homehub-background') }
    $repository = Split-Path $PSScriptRoot
    Push-Location $repository
    try { Invoke-Program 'cargo' (@('build', '--release') + ($names | ForEach-Object { '--bin', $_ })) }
    finally { Pop-Location }
}

# Programs that run cannot be replaced. The app is asked to close, and the hub finishes what it is doing.
Get-Process 'homehub' -ErrorAction SilentlyContinue | Where-Object Path -Like "$programs\*" | ForEach-Object {
    [void]$_.CloseMainWindow()
    if (-not $_.WaitForExit(5000)) { $_.Kill(); $_.WaitForExit() }
}
if (Test-Path $server) {
    Invoke-Program $server @('stop')
    Get-Process 'homehub-background' -ErrorAction SilentlyContinue | Where-Object Path -Like "$programs\*" |
        Wait-Process -Timeout 30
}

if ($Remove) {
    if (Test-Path $server) { Invoke-Program $server @('start-by-itself', 'off') }
    Remove-Item $shortcut -ErrorAction SilentlyContinue
    if (Test-Path $programs) { Remove-Item $programs -Recurse }
    Write-Host 'Private Home Hub is gone. Its data is still in' (Join-Path $env:LOCALAPPDATA 'PrivateHomeHub')
    return
}

New-Item $programs -ItemType Directory -Force | Out-Null
foreach ($name in $names) { Copy-Item (Join-Path $repository "target\release\$name.exe") $programs -Force }

$link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
$link.TargetPath = Join-Path $programs 'homehub.exe'
$link.WorkingDirectory = $programs
$link.Description = 'Your home, on your own computer'
$link.Save()

if (-not $AppOnly) {
    if ($NoAutomaticStart) { Invoke-Program $server @('start-by-itself', 'off') }
    elseif (-not $isUpdate) { Invoke-Program $server @('start-by-itself', 'on') }
    Start-Process (Join-Path $programs 'homehub-background.exe')
}
Start-Process (Join-Path $programs 'homehub.exe')
Write-Host 'Private Home Hub is in your Start menu.'
