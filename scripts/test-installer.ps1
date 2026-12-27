# Run only on a disposable GitHub-hosted Windows worker.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Requires an isolated GitHub-hosted runner.'
}
$setup = (Get-Item 'dist\StarDesk-*-windows-x64-setup.exe').FullName
$testRoot = Join-Path $env:RUNNER_TEMP ([guid]::NewGuid().ToString())
$destination = Join-Path $testRoot '自定义 StarDesk'
$reference = Join-Path $testRoot 'portable'
Expand-Archive -Path 'dist\StarDesk-*-windows-x64.zip' -DestinationPath $reference
function Invoke-Setup([switch]$Remember) {
    $flags = @('/SP-','/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/NOICONS','/TASKS=wallpapers','/NOCLOSEAPPLICATIONS','/NORESTARTAPPLICATIONS')
    if (!$Remember) { $flags += ('/DIR="' + $destination + '"') }
    $p = Start-Process -FilePath $setup -WindowStyle Hidden -Wait -PassThru -ArgumentList $flags
    if ($p.ExitCode) { throw "Installer returned $($p.ExitCode)" }
}
Invoke-Setup
foreach ($file in Get-ChildItem -LiteralPath $reference -File -Recurse) {
    $copy = Join-Path $destination ([IO.Path]::GetRelativePath($reference, $file.FullName))
    if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne (Get-FileHash -LiteralPath $copy).Hash) {
        throw "Installation mismatch for $copy"
    }
}
if (Test-Path -LiteralPath (Join-Path $reference 'Wallpapers')) { throw 'Portable archive includes media.' }
foreach ($item in (Get-Content -LiteralPath 'scripts/media.json' -Raw | ConvertFrom-Json).files) {
    $copy = Join-Path "$destination/Wallpapers/Default" $item.path
    if ((Get-FileHash -LiteralPath $copy).Hash -ne $item.sha256) { throw "Wrong downloaded wallpaper $copy" }
}
$example = Join-Path $destination 'Wallpapers\Default\images\wind.png'
$personal = Join-Path $destination 'Wallpapers\personal.txt'
Remove-Item -LiteralPath $example
Set-Content -LiteralPath $personal 'keep'
$engine = Join-Path $destination 'StarDeskEngine.exe'
Remove-Item -LiteralPath $engine
Invoke-Setup -Remember
if (!(Test-Path -LiteralPath $engine)) { throw 'Previous install directory was ignored.' }
if ((Test-Path -LiteralPath $example) -or (Get-Content -LiteralPath $personal) -ne 'keep') {
    throw 'Upgrade did not preserve wallpaper changes.'
}
$uninstall = Join-Path $destination 'unins000.exe'
$p = Start-Process -FilePath $uninstall -WindowStyle Hidden -Wait -PassThru -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART'
if ($p.ExitCode -or (Get-Content -LiteralPath $personal) -ne 'keep' -or (Test-Path -LiteralPath (Join-Path $destination 'StarDesk.exe'))) {
    throw 'Uninstall check failed.'
}
