function Invoke-OpenListPost([string]$Endpoint, [hashtable]$Data) {
    Invoke-RestMethod -Uri "$origin/api/$Endpoint" -Method Post -MaximumRedirection 0 -TimeoutSec 30 -ContentType 'application/json; charset=utf-8' -Body ($Data | ConvertTo-Json -Compress)
}

# Read-only release mounts. Use the same guest access and /d URLs as the apps.
function Confirm-ReleaseDirectory([string]$Path, [string]$Tag) {
    for ($i = 0; $i -lt 5; $i++) {
        try {
            $result = Invoke-OpenListPost 'fs/list' @{path = $Path; page = 1; per_page = 0}
            if ($result.code -eq 200 -and ($result.data.content | Where-Object {
                $_.is_dir -and $_.name -ceq $Tag
            })) { return }
        } catch {
            if ($i -eq 4) { throw }
        }
        if ($i -lt 4) { Start-Sleep -Seconds 15 }
    }
    throw "The public mirror has not listed $Path/$Tag yet."
}

function Confirm-PublicFile([string]$Path, [IO.FileInfo]$File) {
    for ($i = 0; $i -lt 3; $i++) {
        try {
            $result = Invoke-OpenListPost 'fs/get' @{path = $Path}
            if ($result.code -ne 200 -or $result.data.name -cne $File.Name -or
                $result.data.is_dir -or $result.data.size -ne $File.Length) {
                throw "Missing file or size mismatch at $Path"
            }
            $url = "$origin/d$Path"
            if ($result.data.sign) { $url += '?sign=' + [uri]::EscapeDataString($result.data.sign) }
            $response = Invoke-WebRequest -Uri $url -TimeoutSec 90
            $response.RawContentStream.Position = 0
            $hash = Get-FileHash -InputStream $response.RawContentStream
            if ($hash.Hash -ne (Get-FileHash -LiteralPath $File.FullName).Hash) {
                throw "SHA-256 mismatch at $Path"
            }
            Write-Output "Verified $Path"
            return
        } catch {
            if ($i -eq 2) { throw "Failed to verify $Path" }
            Start-Sleep -Seconds 4
        }
    }
}
