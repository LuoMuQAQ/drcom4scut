param([Parameter(Mandatory=$true)][string]$Scratch)
$ErrorActionPreference = 'Stop'
$root = Join-Path $Scratch ('preview-paths-' + [guid]::NewGuid().ToString('N'))
$project = Join-Path $root 'project space'
$scripts = Join-Path $project 'scripts'
New-Item -ItemType Directory $scripts -Force | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'resolve-preview.ps1') $scripts
$test = Join-Path $scripts 'probe.ps1'
@'
. (Join-Path $PSScriptRoot 'resolve-preview.ps1')
function Check($path, $expected) { if ($path -ne $expected) { throw "Wrong path: $path, expected $expected" } }
$relative = 'x86_64-pc-windows-msvc\release\examples\ui_preview.exe'
$isolated = Join-Path (Get-Location).Path 'isolated build'
$fresh = Join-Path $isolated $relative
$old = Join-Path (Split-Path -Parent $PSScriptRoot) (Join-Path 'target' $relative)
New-Item -ItemType Directory (Split-Path -Parent $fresh), (Split-Path -Parent $old) -Force | Out-Null
Set-Content -LiteralPath $fresh 'fresh sentinel'
$env:CARGO_TARGET_DIR = 'isolated build'
Check (Resolve-PreviewExe '') $fresh
Set-Content -LiteralPath $old 'old sentinel'
Check (Resolve-PreviewExe '') $fresh
Check (Resolve-PreviewExe $old) $old
$env:CARGO_TARGET_DIR = $isolated
Check (Resolve-PreviewExe '') $fresh
$env:CARGO_TARGET_DIR = 'missing build'
try { $null = Resolve-PreviewExe ''; throw 'unexpected fallback' } catch { if ($_ -notmatch 'Preview executable not found:.*missing build') { throw } }
Remove-Item Env:CARGO_TARGET_DIR
Check (Resolve-PreviewExe '') $old
Write-Host 'PASS: relative/absolute target, spaces, explicit override, absent path, old copy coexistence'
'@ | Set-Content -LiteralPath $test -Encoding UTF8
Push-Location $root
try { & $test } finally { Pop-Location }
