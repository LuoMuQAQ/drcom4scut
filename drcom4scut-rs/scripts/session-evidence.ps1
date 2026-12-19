# Observe only an isolated offline session host and its test directory.
param(
    [Parameter(Mandatory=$true)][string]$Exe,
    [Parameter(Mandatory=$true)][string]$OutDir,
    [int]$Cycles = 2
)
$ErrorActionPreference = 'Stop'
if (Test-Path -LiteralPath $OutDir) { throw 'Use a new output directory' }
New-Item -ItemType Directory -Path $OutDir | Out-Null
$root = Join-Path $OutDir 'data'
$processSource = 'drcom-process-' + [guid]::NewGuid().ToString('N')
$fileSource = 'drcom-file-' + [guid]::NewGuid().ToString('N')
$renameSource = $fileSource + '-rename'
$traceAvailable = $false
$watch = New-Object IO.FileSystemWatcher($OutDir)
$watch.IncludeSubdirectories = $true
$watch.NotifyFilter = [IO.NotifyFilters]'FileName,DirectoryName'
$proc = $null
try {
    try {
        Register-WmiEvent -Query 'SELECT * FROM Win32_ProcessStartTrace' -SourceIdentifier $processSource | Out-Null
        $traceAvailable = $true
    } catch {
        Write-Host "Process start trace unavailable: $($_.Exception.Message)"
    }
    Register-ObjectEvent -InputObject $watch -EventName Created -SourceIdentifier $fileSource | Out-Null
    Register-ObjectEvent -InputObject $watch -EventName Renamed -SourceIdentifier $renameSource | Out-Null
    $watch.EnableRaisingEvents = $true
    $proc = Start-Process -FilePath $Exe -ArgumentList "--cycles $Cycles --out `"$root`"" -PassThru -NoNewWindow -RedirectStandardOutput (Join-Path $OutDir 'stdout.txt') -RedirectStandardError (Join-Path $OutDir 'stderr.txt')
    # Retain a native process handle before the process exits; Windows
    # PowerShell otherwise sometimes returns a null ExitCode after WaitForExit.
    $null = $proc.Handle
    if (!$proc.WaitForExit(120000)) { throw 'Offline session host timed out' }
    if ($proc.ExitCode -ne 0) { throw "Offline session host failed: $($proc.ExitCode)" }
    $childStarts = @()
    if ($traceAvailable) {
        $events = @(Get-Event -SourceIdentifier $processSource -ErrorAction SilentlyContinue)
        $childStarts = @($events | Where-Object { $_.SourceEventArgs.NewEvent.ParentProcessID -eq $proc.Id })
        # Seeing the host's own start proves the subscription was delivering.
        $hostStarts = @($events | Where-Object { $_.SourceEventArgs.NewEvent.ProcessID -eq $proc.Id })
        if ($hostStarts.Count -eq 0) { $traceAvailable = $false; Write-Host 'Process trace did not observe the host start; inconclusive' }
        elseif ($childStarts.Count -ne 0) {
            $childStarts | ForEach-Object {
                $event = $_.SourceEventArgs.NewEvent
                Write-Host "Child image=$($event.ProcessName) pid=$($event.ProcessID) parent=$($event.ParentProcessID)"
            }
            throw "Unexpected child process starts: $($childStarts.Count)"
        }
    }
    $files = @()
    foreach ($source in @($fileSource, $renameSource)) {
        $files += @(Get-Event -SourceIdentifier $source -ErrorAction SilentlyContinue | ForEach-Object { $_.SourceEventArgs.FullPath })
    }
    if ($files.Count -eq 0) { throw 'File creation trace did not deliver events' }
    if ($files | Where-Object { $_ -match '(?i)\bdrcom4scut\.exe$|[\\/]runtime([\\/]|$)' }) { throw 'Unexpected legacy core file activity' }
    $files | Sort-Object -Unique | Set-Content -LiteralPath (Join-Path $OutDir 'file-events.txt')
    Write-Host "host=$($proc.Id) process_trace=$traceAvailable child_starts=$($childStarts.Count) file_events=$($files.Count)"
    if (!$traceAvailable) { Write-Host 'Process creation evidence is unavailable; file tracing and lifecycle passed.' }
} finally {
    $watch.EnableRaisingEvents = $false
    foreach ($source in @($processSource, $fileSource, $renameSource)) {
        Unregister-Event -SourceIdentifier $source -ErrorAction SilentlyContinue
        Remove-Event -SourceIdentifier $source -ErrorAction SilentlyContinue
    }
    $watch.Dispose()
    if ($null -ne $proc -and !$proc.HasExited) { Stop-Process -Id $proc.Id -Force }
}
