<#
.SYNOPSIS
Signs a version that GitHub has built, and publishes it if you say so.

.DESCRIPTION
1. Write what is new into NEWS.md, commit it, and start the workflow Release on GitHub with the version. It builds the
   programs for all systems into a draft, which nobody else sees.
2. Run this. It gets the draft, checks that all tests have passed and that GitHub has built every file from that very
   commit, and signs all of them with your release key. The key never leaves this computer.
3. Run it again with -Publish. GitHub adds the tag to the commit, and from then on, every hub gets the version
   automatically.

The repository, the key and the name of NEWS.md come from publisher.toml.

Needs the command line program of GitHub, https://cli.github.com, signed in as somebody who may write to the repository.
On a computer without it, `homehub-release sign` needs only the small unsigned.json that `homehub-release describe` has
written somewhere else, and gives back release.json.

.PARAMETER Version
Such as 0.2.0.

.PARAMETER Key
The file with your release key. `cargo run --bin homehub-release -- new-key <file>` has made it.

.PARAMETER Publish
Makes a signed draft public.
#>
param([Parameter(Mandatory)][string]$Version, [string]$Key, [switch]$Publish)

$ErrorActionPreference = 'Stop'
$tag = "v$Version"

function Invoke-Program([string]$path, [string[]]$arguments) {
    & $path @arguments
    if ($LASTEXITCODE -ne 0) { throw "$path $($arguments[0]) failed" }
}

# What publisher.toml says, which is what the programs know as well.
function Get-Publisher([string]$name) {
    $line = Get-Content 'publisher.toml' | Where-Object { $_ -match "^$name = `"(.*)`"$" }
    if (-not $line) { throw "publisher.toml doesn't say what the $name is." }
    $line -replace '^.*?"(.*)"$', '$1'
}

Push-Location (Split-Path $PSScriptRoot)
try {
    $repository = (Get-Publisher 'repository') -replace '^https://github\.com/', ''
    if ($Publish) {
        $files = gh release view $tag --repo $repository --json assets --jq '.assets[].name'
        if ($files -notcontains 'release.json') { throw "Version $Version is not signed yet." }
        Invoke-Program 'gh' @('release', 'edit', $tag, '--repo', $repository, '--draft=false', '--latest')
        Write-Host "Version $Version was published."
        return
    }
    if (-not $Key) { throw 'Specify your release key with -Key.' }
    $commit = gh release view $tag --repo $repository --json targetCommitish --jq '.targetCommitish'
    if ($commit -notmatch '^[0-9a-f]{40}$') { throw "There is no draft of version $Version on GitHub." }
    $runs = gh run list --repo $repository --workflow release.yml --commit $commit --json conclusion,displayTitle |
        ConvertFrom-Json | Where-Object displayTitle -eq "Version $Version"
    if (@($runs)[0].conclusion -ne 'success') { throw "The build of version $Version on GitHub isn't finished or has failed." }

    $folder = Join-Path 'target' "release-$Version"
    if (Test-Path $folder) { Remove-Item $folder -Recurse }
    New-Item $folder -ItemType Directory | Out-Null
    Invoke-Program 'gh' @('release', 'download', $tag, '--repo', $repository, '--dir', $folder)
    # Such as one that was signed before.
    $scripts = 'install.sh', 'helper.sh', 'relay.sh'
    Remove-Item (Join-Path $folder 'release.json'), ($scripts | ForEach-Object { Join-Path $folder $_ }) `
        -ErrorAction SilentlyContinue
    foreach ($file in Get-ChildItem $folder) {
        Invoke-Program 'gh' @('attestation', 'verify', $file.FullName, '--repo', $repository, '--source-digest',
            $commit, '--signer-workflow', "$repository/.github/workflows/release.yml")
    }
    $tool = @('run', '--release', '--bin', 'homehub-release', '--')
    Invoke-Program 'cargo' ($tool + @('describe', $folder, '--version', $Version, '--news', (Get-Publisher 'news')))
    Invoke-Program 'cargo' ($tool + @('sign', $folder, '--key', $Key))
    # With another key, no hub would accept it.
    Invoke-Program 'cargo' ($tool + @('check', $folder, '--fingerprint', (Get-Publisher 'key')))
    # The scripts in the repository name the official one.
    foreach ($script in $scripts) {
        $text = [IO.File]::ReadAllText((Resolve-Path "scripts\$script"))
        $text = $text.Replace('github.com/emilmuller/privatehomehub/', "github.com/$repository/")
        [IO.File]::WriteAllText((Join-Path (Resolve-Path $folder) $script), $text)
    }
    $files = @('release.json') + $scripts | ForEach-Object { Join-Path $folder $_ }
    Invoke-Program 'gh' (@('release', 'upload', $tag) + $files + @('--repo', $repository, '--clobber'))
    Write-Host "Version $Version is signed. To publish it, run this again with -Publish."
}
finally { Pop-Location }
