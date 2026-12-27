param(
    [switch]$PortableOnly,
    [string]$OutputDir = 'dist',
    [ValidateSet('x64','x86')][string]$Architecture = 'x64'
)
$ErrorActionPreference = 'Stop'

function Get-InnoSetupCompiler([string]$Stage, [string]$TargetDir) {
    $candidates = @(Get-Command ISCC.exe -All -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source)
    foreach ($root in $env:ProgramFiles, [Environment]::GetFolderPath('ProgramFilesX86'), "$env:LOCALAPPDATA\Programs") {
        $candidates += @(Get-ChildItem -Path "$root\Inno Setup *\ISCC.exe" -ErrorAction SilentlyContinue |
            Sort-Object FullName -Descending | Select-Object -ExpandProperty FullName)
    }
    foreach ($path in $candidates) {
        $languages = Join-Path (Split-Path -Parent $path) 'Languages'
        if ((Test-Path -LiteralPath "$languages\ChineseSimplified.isl") -and
            (Test-Path -LiteralPath "$languages\ChineseTraditional.isl")) { return $path }
    }

    # Older build hosts lack the Chinese translations. Use a verified, build-only
    # copy of the compiler without installing anything on the host.
    $package = 'tools.innosetup.7.1.1.nupkg'
    $hash = '116CC1548C861F2F9BB9AEF9B3017ED834E49804B6435853A8B6BA2E8F76BA67'
    $archive = Join-Path $TargetDir $package
    if (!(Test-Path -LiteralPath $archive) -or (Get-FileHash -LiteralPath $archive).Hash -ne $hash) {
        $download = Join-Path $Stage $package
        Invoke-WebRequest -Uri "https://api.nuget.org/v3-flatcontainer/tools.innosetup/7.1.1/$package" -OutFile $download
        if ((Get-FileHash -LiteralPath $download).Hash -ne $hash) { throw 'Inno Setup package checksum mismatch.' }
        Copy-Item -LiteralPath $download -Destination $archive -Force
    }
    $compilerDir = Join-Path $Stage 'compiler'
    [System.IO.Compression.ZipFile]::ExtractToDirectory($archive, $compilerDir)
    return (Join-Path $compilerDir 'tools\ISCC.exe')
}

Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    $metadata = cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Cannot read Cargo metadata.' }
    $version = $metadata.packages[0].version
    if ($version -cnotmatch '^\d+\.\d+\.\d+$') { throw 'Only stable releases can be packaged.' }
    if ((rustc -vV) -notcontains 'host: x86_64-pc-windows-msvc') {
        throw 'Use the x86_64-pc-windows-msvc toolchain.'
    }
    $target = if ($Architecture -eq 'x86') { 'i686-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
    cargo build --release --locked --target $target --bins
    if ($LASTEXITCODE) { throw 'Build failed.' }
    $out = (New-Item -ItemType Directory -Path $OutputDir -Force).FullName
    # Never include user imports, previously built packages or settings in a release.
    $stage = Join-Path $metadata.target_directory ("package-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $stage | Out-Null
    foreach ($name in 'StarDesk.exe','StarDeskEngine.exe') {
        $exe = Join-Path $stage $name
        Copy-Item -LiteralPath (Join-Path $metadata.target_directory "$target\release\$name") -Destination $exe
        $bin = Get-Item -LiteralPath $exe
        if ($bin.VersionInfo.ProductVersion -cne $version -or $bin.Length -gt 20MB) {
            throw "Unexpected product version or embedded media in $name"
        }
    }
    foreach ($name in 'usage.md','Lucide-LICENSE.txt','ThirdPartyNotices.txt') {
        Copy-Item -LiteralPath "docs\$name" -Destination $stage
    }
    $prefix = "StarDesk-$version-windows-$Architecture"
    $zip = Join-Path $out "$prefix.zip"
    Compress-Archive -Path "$stage\*" -DestinationPath $zip -CompressionLevel Optimal -Force
    Get-Item -LiteralPath $zip | Select-Object FullName,Length
    if (!$PortableOnly) {
        $compiler = Get-InnoSetupCompiler $stage $metadata.target_directory
        $defines = @()
        if ($Architecture -eq 'x86') { $defines += '/DX86Build' }
        & $compiler /Qp @defines "/DStage=$stage" "/DVersion=$version" "/O$out" "/F$prefix-setup" "$PSScriptRoot\StarDesk.iss"
        if ($LASTEXITCODE) { throw 'Installer build failed.' }
        Get-Item -LiteralPath (Join-Path $out "$prefix-setup.exe") | Select-Object FullName,Length
    }
} finally {
    if ($stage -and (Test-Path -LiteralPath $stage)) {
        $root = (Resolve-Path -LiteralPath $metadata.target_directory).Path
        $full = (Resolve-Path -LiteralPath $stage).Path
        if ((Split-Path $full) -eq $root -and (Split-Path $full -Leaf) -cmatch '^package-[0-9a-f]{32}$') {
            Remove-Item -LiteralPath $full -Recurse -Force
        }
    }
    Pop-Location
}
