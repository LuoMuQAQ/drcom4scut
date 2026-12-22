# Build GUI with proper environment isolation
# This script ensures the pinned stable MSVC toolchain is used

$ErrorActionPreference = "Stop"

Write-Host "Building TideLink..." -ForegroundColor Green

# Save current PATH
$originalPath = $env:PATH

try {
    Push-Location $PSScriptRoot
    # Remove any Unix-style paths that might contain conflicting 'link' command
    $env:PATH = ($env:PATH -split ';' | Where-Object { 
        $_ -notmatch 'Git\\usr\\bin'
    }) -join ';'
    
    Write-Host "Cleaned PATH to avoid Unix link command conflict" -ForegroundColor Yellow
    
    # Build release version
    Write-Host "`nCompiling release build..." -ForegroundColor Cyan
    cargo +1.100.1-x86_64-pc-windows-msvc build --locked --release --target x86_64-pc-windows-msvc --bin drcom4scutGUI
    
    if ($LASTEXITCODE -ne 0) {
        throw "GUI build failed with exit code $LASTEXITCODE"
    }
    
    Write-Host "`nGUI build completed successfully!" -ForegroundColor Green
    $targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot 'target' }
    $exePath = Join-Path $targetDir 'x86_64-pc-windows-msvc\release\drcom4scutGUI.exe'
    Write-Host "Output: $exePath" -ForegroundColor Cyan
    
    # Show file info
    if (Test-Path $exePath) {
        $fileInfo = Get-Item $exePath
        Write-Host "`nBinary size: $($fileInfo.Length) bytes" -ForegroundColor Yellow
        
        # Calculate SHA-256 (Get-FileHash is unavailable in some PowerShell hosts).
        $sha = [Security.Cryptography.SHA256]::Create()
        try {
            $stream = [IO.File]::OpenRead($exePath)
            try { $hash = ([BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '').ToLowerInvariant() }
            finally { $stream.Dispose() }
        } finally { $sha.Dispose() }
        Write-Host "SHA-256: $hash" -ForegroundColor Yellow
    }
    
} finally {
    Pop-Location
    # Restore original PATH
    $env:PATH = $originalPath
}

Write-Host "`nBuild complete!" -ForegroundColor Green
