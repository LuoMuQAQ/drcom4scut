# Resolve at the caller's current directory, with the same precedence as cargo.
function Resolve-PreviewExe([string]$Exe, [string]$Profile = 'release') {
    if ([string]::IsNullOrWhiteSpace($Exe)) {
        $target = $env:CARGO_TARGET_DIR
        if ([string]::IsNullOrWhiteSpace($target)) {
            $target = Join-Path (Split-Path -Parent $PSScriptRoot) 'target'
        }
        $Exe = Join-Path $target "x86_64-pc-windows-msvc\$Profile\examples\ui_preview.exe"
    }
    if (![System.IO.Path]::IsPathRooted($Exe)) { $Exe = Join-Path (Get-Location).Path $Exe }
    $path = [System.IO.Path]::GetFullPath($Exe)
    if (!(Test-Path -LiteralPath $path -PathType Leaf)) { throw "Preview executable not found: $path" }
    Write-Host "Preview executable: $path"
    return $path
}
