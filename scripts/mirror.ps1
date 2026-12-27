# Verify the two public OpenList release mounts against the original GitHub files.
$ErrorActionPreference = 'Stop'
$origin = 'https://oss.xzncraft.cn'
$dist = Join-Path $PSScriptRoot '..\dist'
$manifest = Get-Content -LiteralPath (Join-Path $dist 'latest.json') -Raw | ConvertFrom-Json
if ($manifest.version -cnotmatch '^\d+\.\d+\.\d+$' -or
    $manifest.filename -cne "StarDesk-$($manifest.version)-windows-x64.zip") {
    throw 'Unexpected release manifest.'
}
$names = @($manifest.filename)
if ($manifest.packages) {
    $formats = [ordered]@{
        windows_portable = 'windows-x64.zip'
        windows_installer = 'windows-x64-setup.exe'
        macos_portable = 'macos-universal.zip'
        macos_arm64_installer = 'macos-arm64.pkg'
        macos_x64_installer = 'macos-x64.pkg'
        macos_universal_installer = 'macos-universal.pkg'
    }
    if ([version]$manifest.version -ge [version]'1.0.4') {
        $formats['windows_x86_portable'] = 'windows-x86.zip'
        $formats['windows_x86_installer'] = 'windows-x86-setup.exe'
    }
    $names = foreach ($key in $formats.Keys) {
        $entry = $manifest.packages.$key
        if ($entry.filename -cne "StarDesk-$($manifest.version)-$($formats[$key])") {
            throw "Missing or unexpected filename for $key"
        }
        $file = Get-Item -LiteralPath (Join-Path $dist $entry.filename)
        if ($file.Length -ne $entry.size -or (Get-FileHash -LiteralPath $file.FullName).Hash -ne $entry.sha256) {
            throw "Invalid package for $key"
        }
        $entry.filename
    }
}
$zip = Get-Item -LiteralPath (Join-Path $dist $manifest.filename)
if ($zip.Length -ne $manifest.size -or (Get-FileHash -LiteralPath $zip.FullName).Hash -ne $manifest.sha256) {
    throw 'The release ZIP does not match latest.json.'
}

$helper = Join-Path $PSScriptRoot 'openlist.ps1'
. $helper
$tag = "v$($manifest.version)"
$verified = 0
foreach ($source in 'CNB', 'GitHub-Mirror') {
    $path = "/xzn/StarDesktop/$source"
    try {
        Confirm-ReleaseDirectory $path $tag
        foreach ($name in @('latest.json', 'SHA256SUMS.txt') + $names) {
            Confirm-PublicFile "$path/$tag/$name" (Get-Item -LiteralPath (Join-Path $dist $name))
        }
        $verified++
    } catch {
        Write-Warning "$source/$tag verification incomplete. $($_.Exception.Message)"
        if ($env:GITHUB_ACTIONS) {
            Write-Output "::warning::Check the $source mount for $tag and retry verification after it syncs."
        }
    }
}
if (!$verified) { throw "No complete mainland mirror for $tag." }
Write-Output "Verified $verified of 2 mainland mirrors for $tag."
