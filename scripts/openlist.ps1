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
    $reply = Invoke-RestMethod -Method Post -Uri "$endpoint/init" -Headers $init -ContentType 'application/octet-stream' -MaximumRedirection 0 -TimeoutSec 150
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
            if ($session.state -ne 'failed_retriable' -and $index -lt $session.frontier) { continue }
            $stream.Position = [long]$index * $chunkSize
            $count = [int][math]::Min([long]$chunkSize, $stream.Length - $stream.Position)
            $bytes = [byte[]]::new($count)
            $stream.ReadExactly($bytes, 0, $count)
            $part['X-Chunk-Index'] = [string]$index
            for ($attempt = 1; $attempt -le 5; $attempt++) {
                # Chunk indices are idempotent, including after an edge timeout.
                $reply = $null
                try {
                    $reply = Invoke-RestMethod -Method Put -Uri "$endpoint/chunk" -Headers $part -ContentType 'application/octet-stream' -Body $bytes -MaximumRedirection 0 -TimeoutSec 150
                    $code = [int]$reply.code
                } catch {
                    $code = [int]$_.Exception.Response.StatusCode
                }
                if ($reply.data.state -eq 'failed_retriable') {
                    throw "Retry the OpenList session from the first chunk."
                }
                if ($reply.data.state -eq 'failed_permanent') {
                    throw "OpenList refused the package."
                }
                if ($code -eq 200) { break }
                if ($attempt -eq 5 -or ($code -lt 500 -and $code -notin 0,408,409,429)) {
                    throw "OpenList rejected chunk $index (code $code)."
                }
                Start-Sleep -Seconds (2 * $attempt)
            }
            Write-Output "Uploaded $($File.Name) chunk $($index + 1)/$($session.total_chunks)"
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
            if ($status.data.state -eq 'failed_permanent') { throw "OpenList refused the package." }
            throw "OpenList stopped processing the package (code $($status.code), state $($status.data.state))."
        }
        Start-Sleep -Seconds 3
    } while ($true)
    $part.Remove('X-Chunk-Index')
    $reply = Invoke-RestMethod -Method Post -Uri "$endpoint/complete" -Headers $part -MaximumRedirection 0 -TimeoutSec 150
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
                try {
                    Invoke-WebRequest -Uri $url -OutFile $temp -TimeoutSec 180
                } catch {
                    Start-Sleep -Seconds 4
                    continue
                }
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

function Publish-File([string]$name) {
    $file = Get-Item -LiteralPath (Join-Path $dist $name)
    $uploadPath = if ($base) { "/$name" } else { "$folder/$name" }
    $headers = @{
        Authorization = $token
        'File-Path' = [uri]::EscapeDataString($uploadPath)
        'As-Task' = 'false'
        Overwrite = 'true'
    }
    if ($file.Length -gt 4MB) {
        # Init resumes a receiving session with matching hashes. OpenList
        # restarts a failed_retriable session when chunk zero is sent again.
        for ($round = 1; $round -le 3; $round++) {
            try {
                $info = Invoke-OpenListPost 'fs/get' @{path = "$folder/$name"}
                if ($info.code -eq 200 -and $info.data.size -eq $file.Length) {
                    Confirm-PublicFile "$folder/$name" $file
                    Write-Output "Already verified $folder/$name"
                    return
                }
                Write-Output "Sending $name (attempt $round/3)"
                Send-OpenListArchive $file $headers
                break
            } catch {
                if ($round -eq 3 -or $_.Exception.Message -eq 'OpenList refused the package.' -or
                    [int]$_.Exception.Response.StatusCode -in 401,403) {
                    throw "Could not upload $name on attempt $round. Check OpenList storage and network availability."
                }
                Write-Warning "Retrying $name after a storage or network failure."
                Start-Sleep -Seconds (8 * $round)
            }
        }
    } else {
        try {
            $result = Invoke-RestMethod -Uri "$origin/api/fs/put" -Method Put -Headers $headers -MaximumRedirection 0 -TimeoutSec 150 -InFile $file.FullName -ContentType 'application/octet-stream'
            if ($result.code -ne 200) { throw "OpenList upload failed for $name with code $($result.code)." }
        } catch {
            if ([int]$_.Exception.Response.StatusCode -notin 504,524,554) { throw }
            # A timed-out response can still leave a finished COS object. Only
            # advance after the same public hash verification as a normal PUT.
            Write-Warning "Timed out waiting for $name. Checking the public copy."
        }
    }
    Confirm-PublicFile "$folder/$name" $file
    Write-Output "Verified $folder/$name"
}
