<#
.SYNOPSIS
Installs Private Home Hub for the current Windows user from this folder, or updates it. No administrator needed.

.DESCRIPTION
For whoever builds the programs themselves. Everybody else opens PrivateHomeHubSetup.exe. A hub from there has an account
of its own. This one runs in yours, so every program that you start can read its data.

Builds the app and the hub, and lets both put themselves into %LOCALAPPDATA%\Programs\PrivateHomeHub. The app is in the
Start menu then, and the hub starts whenever you sign in to Windows. An update leaves that the way it is set in the app.
The data of the hub is somewhere else and stays as it is.

.PARAMETER AppOnly
For a computer that uses a hub that runs on another one.

.PARAMETER NoAutomaticStart
The hub does not start with Windows. The app starts it when somebody wants that. The automatic start can be switched on
later in the app, under Settings, Your home.

.PARAMETER Remove
Takes the programs away again. The data stays in %LOCALAPPDATA%\PrivateHomeHub. The settings of Windows can do this too.
#>
param([switch]$AppOnly, [switch]$NoAutomaticStart, [switch]$Remove)

$ErrorActionPreference = 'Stop'
$repository = Split-Path $PSScriptRoot
$built = Join-Path $repository 'target\release'

function Invoke-Program([string]$path, [string[]]$arguments) {
    & $path @arguments
    if ($LASTEXITCODE -ne 0) { throw "$path $arguments failed" }
}

if ($Remove) {
    $app = Join-Path $env:LOCALAPPDATA 'Programs\PrivateHomeHub\homehub.exe'
    if (Test-Path $app) { Start-Process $app '--uninstall', '--quiet' -Wait }
    Write-Host 'Private Home Hub was uninstalled. Your data is still in' (Join-Path $env:LOCALAPPDATA 'PrivateHomeHub')
    return
}

$names = if ($AppOnly) { @('homehub') } else { @('homehub', 'homehub-server', 'homehub-background') }
Push-Location $repository
try { Invoke-Program 'cargo' (@('build', '--release') + ($names | ForEach-Object { '--bin', $_ })) }
finally { Pop-Location }

if (-not $AppOnly) {
    $install = @('install', '--user')
    if ($NoAutomaticStart) { $install += '--no-automatic-start' }
    Invoke-Program (Join-Path $built 'homehub-server.exe') $install
}
# Puts itself in place and opens from there.
Start-Process (Join-Path $built 'homehub.exe') '--install' -Wait
Write-Host 'Private Home Hub was installed. Open it from the Start menu.'
