# Copy GitHub's published packages unchanged. Credentials are available only in
# the upload step. A failed transfer must not advertise a new version.
$ErrorActionPreference = 'Stop'
$origin = 'https://oss.xzncraft.cn'
$folders = @('/xzn/StarDesktop', '/stardesktop', '/xzn/stardesktop')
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

$helper = Join-Path $PSScriptRoot 'openlist.ps1'
. $helper
$token = $env:OPENLIST_TOKEN
if ($env:OPENLIST_USERNAME -and $env:OPENLIST_PASSWORD) {
    $login = Invoke-OpenListPost 'auth/login' @{
        username = $env:OPENLIST_USERNAME
        password = $env:OPENLIST_PASSWORD
    }
    if ($login.code -ne 200 -or !$login.data.token) { throw 'OpenList login failed.' }
    $token = $login.data.token
    if ($env:GITHUB_ACTIONS) { Write-Output "::add-mask::$token" }
}
if (!$token) { throw 'OpenList credentials required.' }
$auth = @{Authorization = $token}
$account = Invoke-RestMethod -Uri "$origin/api/me" -Headers $auth -MaximumRedirection 0 -TimeoutSec 30
if ($account.code -ne 200 -or !$account.data.base_path -or $account.data.role -eq 1) {
    throw 'Check the OpenList publishing account.'
}
$base = $account.data.base_path.TrimEnd('/')
$guest = Invoke-RestMethod -Uri "$origin/api/me" -MaximumRedirection 0 -TimeoutSec 30
if ($guest.code -ne 200 -or $guest.data.role -ne 1 -or $null -eq $guest.data.permission) {
    throw 'Cannot verify guest permissions.'
}
$folder = $null
foreach ($path in $folders) {
    if ($base -and $base -cne $path) { continue }
    $listing = Invoke-OpenListPost 'fs/list' @{path = $path; page = 1; per_page = 1}
    if ($listing.code -eq 200) {
        # OpenList v4.2.10 fsread.go checks CanWrite AND (CanWriteContent OR
        # write_content_bypass). CanWriteContent is permission bit 3.
        if ($listing.data.write -and (($guest.data.permission -band 8) -or $listing.data.write_content_bypass)) {
            throw 'Disable guest uploads on the public release folder.'
        }
        $folder = $path
        break
    }
}
if (!$folder) { throw 'Check the publishing account base path and public access to /xzn/StarDesktop.' }

# Keep the credential inside the job. Use a single login and limit simultaneous
# multipart sessions. Never publish a manifest for a partially synced release.
$results = $names | ForEach-Object -Parallel {
    $ErrorActionPreference = 'Stop'
    $dist = $using:dist
    $origin = $using:origin
    $folder = $using:folder
    $base = $using:base
    $auth = $using:auth
    $token = $auth.Authorization
    $scriptPath = $using:helper
    . $scriptPath
    Publish-File $_
} -ThrottleLimit 3 -AsJob
$results | Wait-Job | Out-Null
$results | Receive-Job -ErrorAction Stop
if ($results.State -ne 'Completed' -or $results.ChildJobs.Count -ne @($names).Count) {
    throw 'Not all packages were verified.'
}
Publish-File 'SHA256SUMS.txt'
Publish-File 'latest.json'
