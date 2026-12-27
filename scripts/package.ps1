param(
    [switch]$PortableOnly,
    [string]$OutputDir = 'dist',
    [ValidateSet('x64','x86')][string]$Architecture = 'x64'
)
$ErrorActionPreference = 'Stop'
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
        $compiler = (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
        if (!$compiler) {
            $compiler = Get-ChildItem -Path (([Environment]::GetFolderPath('ProgramFilesX86')) + '\Inno Setup *\ISCC.exe'),"$env:ProgramFiles\Inno Setup *\ISCC.exe" -ErrorAction SilentlyContinue |
                Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
        }
        if (!$compiler) { throw 'Install Inno Setup 6.3 or later, or specify -PortableOnly.' }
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
