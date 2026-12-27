# Publish versioned media once. Never replace a file pinned by an older client.
$ErrorActionPreference = 'Stop'
$manifest = Get-Content -LiteralPath "$PSScriptRoot/media.json" -Raw | ConvertFrom-Json
if ($manifest.folder -cnotmatch '^Wallpapers/v[1-9][0-9]*$' -or $manifest.revision -cnotmatch '^[0-9a-f]{40}$') {
    throw 'Invalid default wallpaper manifest.'
}
$dist = (Resolve-Path -LiteralPath "$PSScriptRoot/../ui").Path
$items = @($manifest.files)
if ($items.Count -ne 7 -or ($items.path | Sort-Object -Unique).Count -ne 7) { throw 'Expected seven media files' }
foreach ($item in $items) {
    if ($item.path -cnotmatch '^(images/[a-z0-9-]+\.png|videos/[a-z0-9-]+\.(jpg|mp4))$') { throw 'Unexpected wallpaper path' }
    $file = Get-Item -LiteralPath (Join-Path $dist $item.path)
    if ($item.size -ne $file.Length -or $item.sha256 -ne (Get-FileHash -LiteralPath $file.FullName).Hash) {
        throw "Incorrect size or digest for $($item.path)"
    }
}
. (Join-Path $PSScriptRoot 'publishing.ps1')
$prefix = $manifest.folder
foreach ($directory in 'Wallpapers', $prefix, "$prefix/images", "$prefix/videos") {
    $test = Invoke-OpenListPost 'fs/get' @{path = "$folder/$directory"}
    if ($test.code -eq 200 -and $test.data.is_dir) { continue }
    $path = if ($base) { "/$directory" } else { "$folder/$directory" }
    $mkdir = Invoke-OpenListPost 'fs/mkdir' @{path = $path} $auth
    if ($mkdir.code -ne 200) { throw "Unable to create $directory (code $($mkdir.code))" }
}
foreach ($item in $items) {
    $file = Get-Item -LiteralPath (Join-Path $dist $item.path)
    $remote = "$folder/$prefix/$($item.path)"
    $info = Invoke-OpenListPost 'fs/get' @{path = $remote}
    if ($info.code -eq 200) {
        Confirm-PublicFile $remote $file
        Write-Output "Already verified $remote"
    } else {
        Publish-File $item.path "$prefix/"
    }
}
