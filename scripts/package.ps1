$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    $metadata = cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Cannot read Cargo metadata.' }
    $version = $metadata.packages[0].version
    if ($version -cnotmatch '^\d+\.\d+\.\d+$') { throw 'Only stable releases can be packaged.' }
    if ((rustc -vV) -notcontains 'host: x86_64-pc-windows-msvc') {
        throw 'Use the x86_64-pc-windows-msvc toolchain to package the portable application.'
    }
    cargo build --release --locked --bins
    if ($LASTEXITCODE -ne 0) { throw 'Build failed.' }
    $binary = Join-Path $metadata.target_directory 'release\stardesk.exe'
    $out = New-Item -ItemType Directory -Path 'dist' -Force
    $exe = Join-Path $out.FullName 'StarDesk.exe'
    $zip = Join-Path $out.FullName "StarDesk-$version-windows-x64.zip"
    Copy-Item -LiteralPath $binary -Destination $exe -Force
    $engine = Join-Path $out.FullName 'StarDeskEngine.exe'
    Copy-Item -LiteralPath (Join-Path $metadata.target_directory 'release\StarDeskEngine.exe') -Destination $engine -Force
    $files = @($exe, $engine)
    foreach ($file in $files) {
        if ((Get-Item -LiteralPath $file).VersionInfo.ProductVersion -cne $version) {
            throw "Unexpected product version in $file"
        }
    }
    foreach ($document in 'usage.md', 'Lucide-LICENSE.txt', 'ThirdPartyNotices.txt') {
        $path = Join-Path $out.FullName $document
        Copy-Item -LiteralPath (Join-Path 'docs' $document) -Destination $path -Force
        $files += $path
    }
    Compress-Archive -LiteralPath $files -DestinationPath $zip -CompressionLevel Optimal -Force
    $hashes = Get-FileHash -LiteralPath $exe,$engine,$zip -Algorithm SHA256
    $hashes | ForEach-Object {
        '{0}  {1}' -f $_.Hash.ToLowerInvariant(), (Split-Path -Leaf $_.Path)
    } | Set-Content -LiteralPath (Join-Path $out.FullName 'SHA256SUMS.txt') -Encoding ascii
    $archive = Get-Item -LiteralPath $zip
    [ordered]@{
        version = $version
        filename = $archive.Name
        size = $archive.Length
        sha256 = $hashes[-1].Hash.ToLowerInvariant()
    } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $out.FullName 'latest.json') -Encoding ascii
    Get-Item -LiteralPath $exe,$engine,$zip | Select-Object FullName,Length
} finally {
    Pop-Location
}
