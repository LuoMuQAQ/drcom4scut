# Standalone CLI maintenance build. GUI publication links the Rust library and
# never calls this script. Use a new isolated output directory by default.
param(
    [string] $OutputDirectory = (Join-Path ([IO.Path]::GetTempPath()) ('drcom-cli-' + [guid]::NewGuid().ToString('N')))
)
$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot 'vendor\drcom4scut-0.3.2'
$output = [IO.Path]::GetFullPath($OutputDirectory)
if ($output -match '[^\x00-\x7F]' -or (Test-Path -LiteralPath $output)) { throw 'Choose a new ASCII-only CLI output directory.' }
New-Item -ItemType Directory -Path $output | Out-Null
$toolchain = 'nightly-2026-09-06-x86_64-pc-windows-gnu'
$details = (& rustc "+$toolchain" --version --verbose | Out-String)
if ($LASTEXITCODE -ne 0 -or $details -notmatch 'f248f4038796913873f11ca65b1b901e311c8dae') { throw 'Unexpected toolchain' }
$env:CARGO_TARGET_DIR = Join-Path $output 'target'
$env:SOURCE_DATE_EPOCH = '1788546015'
$env:RUSTFLAGS = '-C link-arg=-Wl,--no-insert-timestamp'
& cargo "+$toolchain" build --manifest-path (Join-Path $source 'Cargo.toml') --locked --release --target x86_64-pc-windows-gnu --bin drcom4scut
if ($LASTEXITCODE -ne 0) { throw 'CLI build failed' }
$exe = Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-gnu\release\drcom4scut.exe'
# --version exits during argument parsing and does not start authentication.
if ((& $exe --version | Out-String).Trim() -ne 'drcom4scut 0.3.2' -or $LASTEXITCODE -ne 0) { throw 'CLI version mismatch' }
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant()
Write-Host "CLI 0.3.2 SHA256 $hash $exe"
