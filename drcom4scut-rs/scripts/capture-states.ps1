# Reproducibly capture every simulated client state with the native preview.
# Defaults to the release preview harness and writes screens/states/.
#
# Usage:
#   powershell -NoProfile -File scripts\capture-states.ps1 [-Exe <ui_preview.exe>] [-OutDir <dir>]
param(
    [string]$Exe = "",
    [string]$OutDir = ""
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($Exe)) {
    $releasePreview = Join-Path $root "target\release\examples\ui_preview.exe"
    $Exe = if (Test-Path -LiteralPath $releasePreview) { $releasePreview } else { Join-Path $root "target\debug\examples\ui_preview.exe" }
}
if ([string]::IsNullOrWhiteSpace($OutDir)) { $OutDir = Join-Path $root "screens\states" }
$Exe = [System.IO.Path]::GetFullPath($Exe)
$OutDir = [System.IO.Path]::GetFullPath($OutDir)
if (!(Test-Path -LiteralPath $Exe)) { throw "Preview executable not found: $Exe" }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$capture = Join-Path $PSScriptRoot "capture-preview.ps1"

$states = @(
    @{ Name = "offline";       Args = "--ui-preview --preview-state=offline" },
    @{ Name = "first";         Args = "--ui-preview --preview-state=first" },
    @{ Name = "connecting";    Args = "--ui-preview --preview-state=connecting" },
    @{ Name = "online";        Args = "--ui-preview --preview-state=online" },
    @{ Name = "waiting";       Args = "--ui-preview --preview-state=waiting" },
    @{ Name = "degraded";      Args = "--ui-preview --preview-state=degraded" },
    @{ Name = "error";         Args = "--ui-preview --preview-state=error" },
    @{ Name = "settings";      Args = "--ui-preview --preview-state=settings" },
    @{ Name = "dark-offline";  Args = "--ui-preview --preview-state=offline --preview-dark" },
    @{ Name = "dark-online";   Args = "--ui-preview --preview-state=online --preview-dark" },
    @{ Name = "dark-settings"; Args = "--ui-preview --preview-state=settings --preview-dark" }
)
foreach ($state in $states) {
    $out = Join-Path $OutDir ($state.Name + ".png")
    & powershell -NoProfile -File $capture -Out $out -Exe $Exe -Arguments $state.Args
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $out)) {
        throw "capture failed for $($state.Name)"
    }
}
Write-Host ("Captured {0} states to {1}" -f $states.Count, $OutDir)
