# 构建 Rust 安装版：原生 Win32 GUI + uninstall + 嵌入二者的 Setup。
# 主程序、安装器和卸载器均使用 Windows 系统字体。
# 三个必踩坑：显式 nightly-gnu、--target gnu、CARGO_TARGET_DIR 纯 ASCII。

param(
    [string]$BuildDirectory = (Join-Path ([System.IO.Path]::GetTempPath()) 'drcom4scut-rs-target'),
    [string]$PayloadDirectory = (Join-Path ([System.IO.Path]::GetTempPath()) 'drcom4scut-rs-payload'),
    [string]$ReleaseDirectory = (Join-Path $PSScriptRoot 'release'),
    # The unversioned release\drcom4scutGUI.exe may be the copy a user is running.
    # Refresh it only when explicitly requested; the versioned artifact is canonical.
    [switch]$UpdateUnversioned
)

$ErrorActionPreference = 'Stop'
if ($BuildDirectory -match '[^\x00-\x7F]' -or $PayloadDirectory -match '[^\x00-\x7F]') {
    throw 'Use ASCII-only -BuildDirectory and -PayloadDirectory paths, e.g. C:\drcom-build and C:\drcom-payload'
}
$env:CARGO_TARGET_DIR = $BuildDirectory
$toolchain = 'nightly-2026-09-06-x86_64-pc-windows-gnu'
$target = 'x86_64-pc-windows-gnu'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $root
$toml = Get-Content -Raw -Encoding UTF8 (Join-Path $root 'Cargo.toml')
if ($toml -notmatch '(?m)^version\s*=\s*"([^"]+)"') { throw 'Missing package version' }
$version = $Matches[1]
$product = (Get-Content -LiteralPath (Join-Path $root 'resources/product-name.txt') -Raw -Encoding UTF8).Trim()

$payload = $PayloadDirectory
New-Item -ItemType Directory -Force -Path $payload | Out-Null

Write-Host 'Building GUI (system fonts, no embedded font payload)...'
Remove-Item Env:DRCOM_GUI_EXE -ErrorAction SilentlyContinue
Remove-Item Env:DRCOM_UNINSTALL_EXE -ErrorAction SilentlyContinue
& cargo "+$toolchain" build --locked --release --target $target --bin drcom4scutGUI
if ($LASTEXITCODE -ne 0) { throw 'cargo build GUI failed' }

Write-Host 'Building uninstall (system fonts)...'
& cargo "+$toolchain" build --locked --release --target $target --bin uninstall
if ($LASTEXITCODE -ne 0) { throw 'cargo build uninstall failed' }

$out = Join-Path $env:CARGO_TARGET_DIR "$target\release"
Copy-Item (Join-Path $out 'drcom4scutGUI.exe') (Join-Path $payload 'drcom4scutGUI.exe') -Force
Copy-Item (Join-Path $out 'uninstall.exe') (Join-Path $payload 'uninstall.exe') -Force

$env:DRCOM_GUI_EXE = (Join-Path $payload 'drcom4scutGUI.exe')
$env:DRCOM_UNINSTALL_EXE = (Join-Path $payload 'uninstall.exe')

Write-Host 'Building setup with embedded payload...'
& cargo "+$toolchain" build --locked --release --target $target --bin drcom4scut-Setup
if ($LASTEXITCODE -ne 0) { throw 'cargo build setup failed' }

$rel = [IO.Path]::GetFullPath($ReleaseDirectory)
$relSetup = Join-Path $rel 'setup'
New-Item -ItemType Directory -Force -Path $rel | Out-Null
New-Item -ItemType Directory -Force -Path $relSetup | Out-Null
$gui = Join-Path $rel "$product-$version.exe"
Copy-Item (Join-Path $payload 'drcom4scutGUI.exe') $gui -Force
if ($UpdateUnversioned) {
    try {
        Copy-Item $gui (Join-Path $rel 'drcom4scutGUI.exe') -Force
        Write-Host "Updated release\drcom4scutGUI.exe"
    } catch {
        Write-Host "Could not replace release\drcom4scutGUI.exe (it may be running); published $gui"
    }
} else {
    Write-Host "Kept release\drcom4scutGUI.exe untouched; canonical artifact: $gui"
}
$setup = Join-Path $relSetup "$product-Setup-$version.exe"
Copy-Item (Join-Path $out 'drcom4scut-Setup.exe') $setup -Force
Remove-Item Env:DRCOM_GUI_EXE
Remove-Item Env:DRCOM_UNINSTALL_EXE

function Sha256Of([string]$path) {
    # Windows PowerShell in this environment may not expose Get-FileHash.
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $stream = [IO.File]::OpenRead($path)
        try {
            ([BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '').ToLowerInvariant()
        } finally {
            $stream.Dispose()
        }
    } finally {
        $sha.Dispose()
    }
}

Write-Host ("GUI     {0}  {1}" -f (Get-Item $gui).Length, (Sha256Of $gui))
Write-Host ("Setup   {0}  {1}" -f (Get-Item $setup).Length, (Sha256Of $setup))
Write-Host ("Uninst  {0}  {1}" -f (Get-Item (Join-Path $payload 'uninstall.exe')).Length, (Sha256Of (Join-Path $payload 'uninstall.exe')))
