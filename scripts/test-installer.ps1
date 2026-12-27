# Run only on a disposable GitHub-hosted Windows worker.
param([ValidateSet('x64','x86')][string]$Architecture = 'x64')
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Requires an isolated GitHub-hosted runner.'
}
$setup = (Get-Item "dist\StarDesk-*-windows-$Architecture-setup.exe").FullName
$testRoot = Join-Path $env:RUNNER_TEMP ([guid]::NewGuid().ToString())
$destination = Join-Path $testRoot '自定义 StarDesk'
$reference = Join-Path $testRoot 'portable'
Expand-Archive -Path "dist\StarDesk-*-windows-$Architecture.zip" -DestinationPath $reference
$systemLanguage = switch -Regex ((Get-UICulture).Name) {
    '^zh-(TW|HK|MO|Hant)' { 'zh_TW'; break }
    '^zh-' { 'zh_CN'; break }
    default { 'en' }
}
function Invoke-Setup([switch]$Remember, [switch]$Updating, [string]$Language) {
    $flags = @('/SP-','/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/NOICONS','/TASKS=wallpapers','/NOCLOSEAPPLICATIONS','/NORESTARTAPPLICATIONS')
    $state = Join-Path $testRoot "$([guid]::NewGuid()).inf"
    $flags += ('/SAVEINF="' + $state + '"')
    if ($Language) { $flags += "/LANG=$Language" }
    if ($Updating) { $flags += '/STARDESKUPDATE=1' }
    if (!$Remember) { $flags += ('/DIR="' + $destination + '"') }
    $p = Start-Process -FilePath $setup -WindowStyle Hidden -Wait -PassThru -ArgumentList $flags
    if ($p.ExitCode) { throw "Installer returned $($p.ExitCode)" }
    $expected = if ($Language) { $Language } else { $systemLanguage }
    if ((Get-Content -LiteralPath $state) -cnotcontains "Lang=$expected") {
        throw "Expected installer language $expected."
    }
}
# Even when launch is unchecked, a completed manual install clears its download
# and older packages, leaving pending upgrades and unrelated files alone.
$cache = (New-Item -Path "$env:LOCALAPPDATA\StarDesk\Updates" -ItemType Directory -Force).FullName
$current = Join-Path $cache (Split-Path -Leaf $setup)
$old = Join-Path $cache "StarDesk-1.0.0-windows-$Architecture.zip"
$pending = Join-Path $cache "StarDesk-99.0.0-windows-$Architecture-setup.exe"
$partial = "$old.123.part"
$other = Join-Path $cache 'personal.zip'
foreach ($file in $current,$old,$pending,$partial,$other) { Set-Content -LiteralPath $file 'test' }
# The next install must re-detect the display language and still remember the path.
Invoke-Setup -Language zh_CN
if ((Test-Path -LiteralPath $old) -or (Test-Path -LiteralPath $current)) { throw 'Obsolete downloads were retained.' }
foreach ($file in $pending,$partial,$other) {
    if ((Get-Content -LiteralPath $file) -ne 'test') { throw "Unexpected cleanup of $file" }
}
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
# Simulate a portable updater alongside an existing custom installation.
# Extract into an isolated directory, without changing the registered path.
$stage = Join-Path $testRoot ('.StarDesk-update-' + [guid]::NewGuid().ToString('N'))
New-Item -Path $stage -ItemType Directory | Out-Null
$stagedSetup = Join-Path $stage 'setup.exe'
Copy-Item -LiteralPath $setup -Destination $stagedSetup
Set-Content -LiteralPath $current 'keep until restart'
$flags = @('/SP-','/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/NOCLOSEAPPLICATIONS','/NORESTARTAPPLICATIONS','/STARDESKPORTABLE=1','/NOICONS',('/DIR="' + $stage + '"'))
$p = Start-Process -FilePath $stagedSetup -WorkingDirectory $stage -ArgumentList $flags -WindowStyle Hidden -Wait -PassThru
if ($p.ExitCode -or @(Get-ChildItem -LiteralPath $stage -Force).Count -ne 3) { throw 'Unexpected files during portable upgrade.' }
if (!(Test-Path -LiteralPath $current)) { throw 'Extraction cleared the download before replacement.' }
foreach ($name in 'StarDesk.exe','StarDeskEngine.exe') {
    if ((Get-FileHash -LiteralPath "$stage\$name").Hash -ne (Get-FileHash -LiteralPath "$reference\$name").Hash) {
        throw "Portable installer extraction mismatch for $name"
    }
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
# A legacy upgrade may have no media directory OR initialization marker.
$library = Join-Path $destination 'Wallpapers'
Rename-Item -LiteralPath $library -NewName 'saved-media'
$personal = Join-Path $destination 'saved-media\personal.txt'
Invoke-Setup -Remember -Language zh_TW
if ((Test-Path -LiteralPath "$library\Default") -or !(Test-Path -LiteralPath "$library\.defaults-initialized")) {
    throw 'Reinstall restored a deleted library.'
}
$uninstall = Join-Path $destination 'unins000.exe'
$p = Start-Process -FilePath $uninstall -WindowStyle Hidden -Wait -PassThru -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART'
if ($p.ExitCode -or (Get-Content -LiteralPath $personal) -ne 'keep' -or (Test-Path -LiteralPath (Join-Path $destination 'StarDesk.exe'))) {
    throw 'Uninstall check failed.'
}

# New target with existing imports, and an explicit update into a completely
# empty target. Even /TASKS=wallpapers must not override either decision.
foreach ($case in 'imports', 'external', 'update') {
    $destination = Join-Path $testRoot $case
    $library = Join-Path $destination 'Wallpapers'
    if ($case -ne 'update') {
        $media = if ($case -eq 'imports') { "$library\Imports\personal" } else { $library }
        New-Item -ItemType Directory -Path $media -Force | Out-Null
        Set-Content -LiteralPath "$media\sample.MP4" 'keep'
    }
    if ($case -eq 'update') { Set-Content -LiteralPath $current 'keep until restart' }
    Invoke-Setup -Updating:($case -eq 'update')
    if ($case -eq 'update' -and !(Test-Path -LiteralPath $current)) { throw 'Update cleared the download before restart.' }
    if (!(Test-Path -LiteralPath "$library\.defaults-initialized") -or (Test-Path -LiteralPath "$library\Default")) {
        throw "Unexpected defaults in $case"
    }
    if ($case -ne 'update' -and (Get-Content -LiteralPath "$media\sample.MP4") -ne 'keep') {
        throw "User wallpaper changed in $case"
    }
    $p = Start-Process -FilePath "$destination\unins000.exe" -WindowStyle Hidden -Wait -PassThru -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART'
    if ($p.ExitCode) { throw "Uninstall failed in $case" }
    Write-Output "Skipped default wallpapers for $case"
}
