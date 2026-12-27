$ErrorActionPreference = 'Stop'
$origin = 'https://oss.xzncraft.cn'
$folders = @('/xzn/StarDesktop', '/stardesktop', '/xzn/stardesktop')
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
