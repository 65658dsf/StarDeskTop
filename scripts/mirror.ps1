# Copy GitHub's published packages unchanged. Credentials are available only in
# the upload step. A failed transfer must not advertise a new version.
$ErrorActionPreference = 'Stop'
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

. (Join-Path $PSScriptRoot 'publishing.ps1')
# The storage provider consumes a stream during upload. Write one package at
# a time so multiple streams do not contend for the same upstream connection.
foreach ($name in $names) {
    Publish-File $name
}
Publish-File 'SHA256SUMS.txt'
Publish-File 'latest.json'
