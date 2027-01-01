<#
.SYNOPSIS
Puts the newest programs from main onto a hub with Linux, and shows what goes on there. For whoever develops the hub.

.DESCRIPTION
A hub for people updates itself to each version that is published. This is for the time in between, on a hub of your own
that runs on another computer, such as a Home Assistant Green:

    scripts\on-hub.ps1 card             Before the first start: lets this computer sign in to the hub on the memory card
    scripts\on-hub.ps1 stick            The same for a USB stick that replaces Home Assistant on a Home Assistant Green
    scripts\on-hub.ps1 start-from-stick Starts that Green from the stick, once. Before that, insert the stick into it and
                                        restart it, so that Home Assistant OS lets this computer sign in
    scripts\on-hub.ps1 update           Builds main on GitHub if that hasn't been done, and installs it on the hub
    scripts\on-hub.ps1 back             Installs the version that ran before
    scripts\on-hub.ps1 status           Version, processor, memory, disk, temperature, antenna
    scripts\on-hub.ps1 log -Follow      What the hub and the smart home write into their logs
    scripts\on-hub.ps1 log-level info,hub_matter=debug
                                        What they write from now on. "usual" goes back to what everyone has
    scripts\on-hub.ps1 restart
    scripts\on-hub.ps1 shell

The hub tries each version with a copy of its data first. If that doesn't work, it goes on with the version before, and
this says why. A version from here is older than the next one that is published, so the hub updates to that by itself.

It signs in as the administrator of that computer, with a key that is only on this one. A hub that wasn't made with a
card needs the public half of the key in /root/.ssh/authorized_keys.

Needs the command line program of GitHub, https://cli.github.com, signed in as somebody who may start workflows in the
repository of publisher.toml.

.PARAMETER Hub
The name or the address of the hub in your network, or of Home Assistant for start-from-stick.

.PARAMETER Commit
Installs this one instead of the newest on main, if GitHub still has its programs. It keeps them for 30 days.

.PARAMETER Web
Builds the web app too, which takes half an hour. Otherwise it comes from an earlier build.
#>
param(
    [Parameter(Mandatory, Position = 0)]
    [ValidateSet('card', 'stick', 'start-from-stick', 'update', 'back', 'status', 'log', 'log-level', 'restart', 'shell')]
    [string]$Action,
    [Parameter(Position = 1)][ValidatePattern('^[\w=,:\[\]{}./-]+$')][string]$Level = 'usual',
    [ValidatePattern('^[\w.:-]+$')][string]$Hub = $(if ($env:HOMEHUB_ON) { $env:HOMEHUB_ON }
        elseif ($Action -eq 'start-from-stick') { 'homeassistant.local' } else { 'homehub.local' }),
    [ValidatePattern('^[0-9a-f]{40}$')][string]$Commit,
    [switch]$Web,
    [int]$Lines = 200,
    [switch]$Follow
)

$ErrorActionPreference = 'Stop'
$keys = Join-Path $HOME '.ssh'
$key = Join-Path $keys 'homehub'
# A card that is written again is another computer for SSH, so what this one knows about hubs is in a file of its own.
$known = Join-Path $keys 'homehub_known_hosts'
$signIn = @('-i', $key, '-o', 'IdentitiesOnly=yes', '-o', 'UserKnownHostsFile=~/.ssh/homehub_known_hosts',
    '-o', 'StrictHostKeyChecking=accept-new', '-o', 'ConnectTimeout=10', '-o', 'ServerAliveInterval=15')

function Invoke-Program([string]$path, [string[]]$arguments) {
    & $path @arguments
    if ($LASTEXITCODE -ne 0) { throw "$path $($arguments[0]) failed" }
}

# The same script does it on the hub that goes with this one.
function Invoke-OnHub([string[]]$words) {
    if (-not (Test-Path $key)) { throw "This computer can't sign in to the hub yet. Insert the card and run this with card." }
    Invoke-Program 'scp' ($signIn + @('-q', (Join-Path $PSScriptRoot 'on-hub.sh'), "root@${Hub}:/run/on-hub.sh"))
    Invoke-Program 'ssh' ($signIn + @("root@$Hub", "sh /run/on-hub.sh $($words -join ' ')"))
}

# The programs that GitHub has built from a commit, for one kind of processor.
function Find-Programs([string]$repository, [string]$name, [string]$commit) {
    $found = gh api "repos/$repository/actions/artifacts?name=$name&per_page=100" | ConvertFrom-Json
    $found.artifacts | Where-Object { -not $_.expired -and $_.workflow_run.head_sha -eq $commit } | Select-Object -First 1
}

function Update-Hub {
    $repository = (Get-Content (Join-Path $PSScriptRoot '..\publisher.toml') |
            Where-Object { $_ -match '^repository = ' }) -replace '^.*github\.com/(.*)"$', '$1'
    $processor = switch (& ssh @signIn "root@$Hub" 'uname -m') {
        'aarch64' { 'arm64' }
        'x86_64' { 'x64' }
        default { throw "No answer from $Hub, or a processor that the hub isn't built for." }
    }
    $name = "hub-$processor"
    $newest = gh api "repos/$repository/commits/main" --jq '.sha'
    if (-not $Commit) { $Commit = $newest }
    $programs = if (-not $Web) { Find-Programs $repository $name $Commit }
    if (-not $programs) {
        if ($Commit -ne $newest) { throw "GitHub doesn't have the programs of $Commit." }
        Write-Host "GitHub builds the programs now, which takes about half an hour, or a minute if nothing in them has changed."
        $since = (Get-Date).ToUniversalTime().AddSeconds(-30).ToString('yyyy-MM-ddTHH:mm:ssZ')
        Invoke-Program 'gh' @('workflow', 'run', 'programs.yml', '--repo', $repository, '--ref', 'main',
            '-f', "processor=$processor", '-f', "web=$($Web.ToString().ToLower())")
        foreach ($try in 1..20) {
            Start-Sleep 3
            $run = gh api "repos/$repository/actions/workflows/programs.yml/runs?event=workflow_dispatch&created=%3E$since" `
                --jq '.workflow_runs[0].id'
            if ($run) { break }
        }
        if (-not $run) { throw "GitHub hasn't started to build." }
        Invoke-Program 'gh' @('run', 'watch', $run, '--repo', $repository, '--interval', '20', '--exit-status', '--compact')
        $programs = Find-Programs $repository $name $Commit
        if (-not $programs) { throw 'Somebody pushed in between. Run this again.' }
    }
    $folder = Join-Path ([IO.Path]::GetTempPath()) "homehub-$($programs.id)"
    if (Test-Path $folder) { Remove-Item $folder -Recurse }
    try {
        Invoke-Program 'gh' @('run', 'download', $programs.workflow_run.id, '--repo', $repository, '--name', $name,
            '--dir', $folder)
        $package = Get-ChildItem $folder -Filter '*.tar.zst'
        Write-Host "Copying $($package.Name) to $Hub"
        Invoke-Program 'scp' ($signIn + @($package.FullName, "root@${Hub}:/var/cache/homehub-new.tar.zst"))
        Invoke-OnHub 'update', '/var/cache/homehub-new.tar.zst'
    }
    finally { Remove-Item $folder -Recurse -ErrorAction SilentlyContinue }
}

# So that nobody has to find out which drive it is.
function Set-Card([switch]$IsStick) {
    $card = Get-PSDrive -PSProvider FileSystem | Where-Object { Test-Path (Join-Path $_.Root 'card.json') }
    if (@($card).Count -ne 1) { throw 'Insert the memory card or the USB stick with the hub, and only that one.' }
    if (-not (Test-Path $key)) {
        New-Item $keys -ItemType Directory -Force | Out-Null
        # As one text, because an empty password gets lost between the arguments in Windows PowerShell.
        $made = Start-Process ssh-keygen "-q -t ed25519 -N `"`" -C homehub -f `"$key`"" -Wait -NoNewWindow -PassThru
        if ($made.ExitCode -ne 0) { throw 'ssh-keygen failed' }
    }
    Copy-Item "$key.pub" (Join-Path $card.Root 'ssh-key.pub')
    Remove-Item $known -ErrorAction SilentlyContinue
    if ($IsStick) {
        # https://developers.home-assistant.io/docs/operating-system/debugging: this is where Home Assistant OS looks,
        # and it needs the line to end as on Linux.
        $letsIn = Join-Path $card.Root 'authorized_keys'
        $line = (Get-Content "$key.pub" -Raw).Trim() + "`n"
        $others = if (Test-Path $letsIn) { [IO.File]::ReadAllText($letsIn).Replace($line, '') }
        [IO.File]::WriteAllText($letsIn, $others + $line)
    }
    Write-Host 'This computer can sign in to the hub on it. To stop that, delete ssh-key.pub and authorized_keys there.'
}

# The stick has the script for that, and it says what is wrong if it can't.
function Start-FromStick {
    $does = 'mkdir -p /tmp/homehub-stick && cd /tmp && { mountpoint -q homehub-stick || ' +
        'mount -o ro /dev/disk/by-partlabel/START homehub-stick; } && ' +
        'sh homehub-stick/from-home-assistant/start-from-stick'
    $says = & ssh @signIn -p 22222 "root@$Hub" $does
    $says | Write-Host
    # It restarts, so the connection may end before everything is said.
    if (-not ($says -match 'starts from the stick now')) { throw "$Hub doesn't start from the stick." }
    Write-Host 'The hub is at homehub.local in 10 to 15 minutes. If it is not, turn the Green off and on: Home Assistant starts.'
}

switch ($Action) {
    'card' { Set-Card }
    'stick' { Set-Card -IsStick }
    'start-from-stick' { Start-FromStick }
    'update' { Update-Hub }
    'log' { Invoke-OnHub (@('log', "$Lines") + @(if ($Follow) { 'follow' })) }
    'log-level' { Invoke-OnHub 'log-level', "'$Level'" }
    'shell' { & ssh @signIn "root@$Hub" }
    default { Invoke-OnHub $Action }
}
