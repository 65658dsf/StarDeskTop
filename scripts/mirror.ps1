# Copy GitHub's published ZIP unchanged. Credentials are available only in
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
$zip = Get-Item -LiteralPath (Join-Path $dist $manifest.filename)
if ($zip.Length -ne $manifest.size -or (Get-FileHash -LiteralPath $zip.FullName).Hash -ne $manifest.sha256) {
    throw 'The release ZIP does not match latest.json.'
}

function Invoke-OpenListPost([string]$Endpoint, [hashtable]$Data) {
    Invoke-RestMethod -Uri "$origin/api/$Endpoint" -Method Post -MaximumRedirection 0 -TimeoutSec 30 -ContentType 'application/json; charset=utf-8' -Body ($Data | ConvertTo-Json -Compress)
}

function Send-OpenListArchive([IO.FileInfo]$File, [hashtable]$UploadHeaders) {
    # OpenList v4.2.10. Keep each request small enough for the CDN timeout.
    $endpoint = "$origin/api/fs/multipart"
    $init = $UploadHeaders.Clone()
    $init['X-File-Size'] = [string]$File.Length
    $init['X-Chunk-Size'] = [string](4MB)
    $init['X-File-Sha256'] = (Get-FileHash -LiteralPath $File.FullName).Hash.ToLowerInvariant()
    $reply = Invoke-RestMethod -Method Post -Uri "$endpoint/init" -Headers $init -ContentType 'application/zip' -MaximumRedirection 0 -TimeoutSec 30
    $session = $reply.data
    $chunkSize = [int]$session.chunk_size
    if ($reply.code -ne 200 -or !$session.upload_id -or $session.size -ne $File.Length -or
        $chunkSize -lt 1MB -or $chunkSize -gt 10MB -or
        $session.total_chunks -ne [math]::Ceiling($File.Length / $chunkSize)) {
        throw "OpenList multipart initialization failed (code $($reply.code))."
    }
    $part = @{Authorization = $init.Authorization; 'X-Upload-Id' = $session.upload_id}
    $stream = $File.OpenRead()
    try {
        for ($index = 0; $index -lt $session.total_chunks; $index++) {
            # A resumed session may already have acknowledged contiguous chunks.
            if ($index -lt $session.frontier) { continue }
            $stream.Position = [long]$index * $chunkSize
            $count = [int][math]::Min([long]$chunkSize, $stream.Length - $stream.Position)
            $bytes = [byte[]]::new($count)
            $stream.ReadExactly($bytes, 0, $count)
            $part['X-Chunk-Index'] = [string]$index
            for ($attempt = 1; $attempt -le 5; $attempt++) {
                # Chunk indices are idempotent, including after an edge timeout.
                try {
                    $reply = Invoke-RestMethod -Method Put -Uri "$endpoint/chunk" -Headers $part -ContentType 'application/octet-stream' -Body $bytes -MaximumRedirection 0 -TimeoutSec 90
                    $code = [int]$reply.code
                } catch {
                    $code = [int]$_.Exception.Response.StatusCode
                }
                if ($code -eq 200) { break }
                if ($attempt -eq 5 -or ($code -lt 500 -and $code -notin 0,408,409,429)) {
                    throw "OpenList rejected chunk $index (code $code)."
                }
                Start-Sleep -Seconds (2 * $attempt)
            }
            Write-Output "Uploaded chunk $($index + 1)/$($session.total_chunks)"
        }
    } finally {
        $stream.Dispose()
    }
    # The object store may finish after the CDN's response deadline. Wait
    # with short read-only requests before closing the multipart session.
    $statusUrl = "$endpoint/status?upload_id=$([uri]::EscapeDataString($session.upload_id))"
    $deadline = [DateTime]::UtcNow.AddMinutes(4)
    do {
        $status = Invoke-RestMethod -Uri $statusUrl -Headers $auth -MaximumRedirection 0 -TimeoutSec 30
        if ($status.code -eq 200 -and $status.data.state -eq 'completed') { break }
        if ($status.code -ne 200 -or $status.data.state -ne 'receiving' -or [DateTime]::UtcNow -ge $deadline) {
            throw "OpenList stopped processing the ZIP (code $($status.code), state $($status.data.state))."
        }
        Start-Sleep -Seconds 3
    } while ($true)
    $part.Remove('X-Chunk-Index')
    $reply = Invoke-RestMethod -Method Post -Uri "$endpoint/complete" -Headers $part -MaximumRedirection 0 -TimeoutSec 30
    if ($reply.code -ne 200) { throw "OpenList multipart completion failed (code $($reply.code))." }
}

function Confirm-PublicFile([string]$Path, [IO.FileInfo]$File) {
    for ($i = 0; $i -lt 5; $i++) {
        $result = Invoke-OpenListPost 'fs/get' @{path = $Path}
        if ($result.code -eq 200 -and $result.data.name -ceq $File.Name -and
            !$result.data.is_dir -and $result.data.size -eq $File.Length) {
            $url = "$origin/d$Path"
            if ($result.data.sign) { $url += '?sign=' + [uri]::EscapeDataString($result.data.sign) }
            $temp = [IO.Path]::GetTempFileName()
            try {
                # Anonymous read-back also checks the signed download path used by StarDesk.
                Invoke-WebRequest -Uri $url -OutFile $temp -TimeoutSec 180
                if ((Get-FileHash -LiteralPath $temp).Hash -eq (Get-FileHash -LiteralPath $File.FullName).Hash) {
                    return
                }
            } finally {
                Remove-Item -LiteralPath $temp -Force
            }
        }
        Start-Sleep -Seconds 4
    }
    throw "The public mirror could not verify $Path."
}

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

foreach ($name in $manifest.filename, 'SHA256SUMS.txt', 'latest.json') {
    $file = Get-Item -LiteralPath (Join-Path $dist $name)
    $uploadPath = if ($base) { "/$name" } else { "$folder/$name" }
    $headers = @{
        Authorization = $token
        'File-Path' = [uri]::EscapeDataString($uploadPath)
        'As-Task' = 'false'
        Overwrite = 'true'
    }
    if ($file.Length -gt 4MB) {
        Send-OpenListArchive $file $headers
    } else {
        $result = Invoke-RestMethod -Uri "$origin/api/fs/put" -Method Put -Headers $headers -MaximumRedirection 0 -TimeoutSec 90 -InFile $file.FullName -ContentType 'application/octet-stream'
        if ($result.code -ne 200) { throw "OpenList upload failed for $name with code $($result.code)." }
    }
    Confirm-PublicFile "$folder/$name" $file
    Write-Output "Verified $folder/$name"
}
