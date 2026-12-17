# Reproducible memory / GDI / USER / handle measurement for the native preview.
# Uses the release preview harness (same controller + UI code, simulated state,
# no real tray, settings, core, Npcap, or network).
#
# Usage:
#   powershell -NoProfile -File scripts\measure-footprint.ps1 [-Exe <ui_preview.exe>] [-OutDir <dir>]
param(
    [string]$Exe = "",
    [string]$OutDir = ""
)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
using System.ComponentModel;
public static class NativeFootprint {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lp);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hwnd, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendMessageBuf(IntPtr hwnd, uint msg, IntPtr wp, StringBuilder lp);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")] public static extern bool GetProcessHandleCount(IntPtr h, out uint count);
    [DllImport("user32.dll")] public static extern uint GetGuiResources(IntPtr h, uint flags);
    [DllImport("psapi.dll", SetLastError = true)] public static extern bool GetProcessMemoryInfo(IntPtr h, ref PROCESS_MEMORY_COUNTERS mc, uint cb);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct PROCESS_MEMORY_COUNTERS {
        public uint cb, PageFaultCount;
        public UIntPtr PeakWorkingSetSize, WorkingSetSize;
        public UIntPtr QuotaPeakPagedPoolUsage, QuotaPagedPoolUsage;
        public UIntPtr QuotaPeakNonPagedPoolUsage, QuotaNonPagedPoolUsage;
        public UIntPtr PagefileUsage, PeakPagefileUsage;
    }
    public class ProcMetrics {
        public ulong WorkingSet, PeakWorkingSet, PrivateBytes;
        public uint Gdi, User, Handles;
    }
    public static string ClassOf(IntPtr hwnd) {
        var sb = new StringBuilder(256); GetClassName(hwnd, sb, sb.Capacity); return sb.ToString();
    }
    public static IntPtr[] TopLevel(uint pid, string cls, bool visibleOnly) {
        var list = new System.Collections.Generic.List<IntPtr>();
        EnumWindows(delegate(IntPtr h, IntPtr lp) {
            uint p; GetWindowThreadProcessId(h, out p);
            if (p == pid && ClassOf(h) == cls && (!visibleOnly || IsWindowVisible(h))) list.Add(h);
            return true;
        }, IntPtr.Zero);
        return list.ToArray();
    }
    public static string Text(IntPtr hwnd) {
        int n = (int)SendMessage(hwnd, 0x000E, IntPtr.Zero, IntPtr.Zero);
        var sb = new StringBuilder(n + 2);
        SendMessageBuf(hwnd, 0x000D, (IntPtr)(n + 1), sb);
        return sb.ToString();
    }
    public static ProcMetrics ReadMetrics(int pid) {
        IntPtr h = OpenProcess(0x0400 | 0x0010, false, (uint)pid);
        if (h == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
        try {
            var mc = new PROCESS_MEMORY_COUNTERS();
            mc.cb = (uint)Marshal.SizeOf(typeof(PROCESS_MEMORY_COUNTERS));
            if (!GetProcessMemoryInfo(h, ref mc, mc.cb)) throw new Win32Exception(Marshal.GetLastWin32Error());
            var m = new ProcMetrics();
            m.WorkingSet = (ulong)mc.WorkingSetSize.ToUInt64();
            m.PeakWorkingSet = (ulong)mc.PeakWorkingSetSize.ToUInt64();
            m.PrivateBytes = (ulong)mc.PagefileUsage.ToUInt64();
            m.Gdi = GetGuiResources(h, 0);
            m.User = GetGuiResources(h, 1);
            uint handles;
            GetProcessHandleCount(h, out handles);
            m.Handles = handles;
            return m;
        } finally { CloseHandle(h); }
    }
}
"@
[NativeFootprint]::SetProcessDPIAware() | Out-Null

$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($Exe)) {
    $releasePreview = Join-Path $root "target\release\examples\ui_preview.exe"
    $Exe = if (Test-Path -LiteralPath $releasePreview) { $releasePreview } else { Join-Path $root "target\debug\examples\ui_preview.exe" }
}
if ([string]::IsNullOrWhiteSpace($OutDir)) { $OutDir = Join-Path $root "screens\perf" }
$Exe = [System.IO.Path]::GetFullPath($Exe)
$OutDir = [System.IO.Path]::GetFullPath($OutDir)
if (!(Test-Path -LiteralPath $Exe)) { throw "Preview executable not found: $Exe" }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$WM_CLOSE = 0x0010
$WM_APP_OPEN = 0x800A
$WM_APP_PREVIEW = 0x801E
$WM_APP_UI_PREVIEW = 0x8012
$CMD_QUERY = 200
$CMD_TOGGLE_TRAY = 103
$passed = 0
function Assert-True([bool]$Condition, [string]$Message) {
    if (!$Condition) { throw "ASSERT FAILED: $Message" }
    $script:passed++
    Write-Host ("PASS  {0}" -f $Message)
}
function Send-Msg([IntPtr]$Hwnd, [uint32]$Msg, [int64]$Wp = 0, [int64]$Lp = 0) {
    return [NativeFootprint]::SendMessage($Hwnd, $Msg, [IntPtr]$Wp, [IntPtr]$Lp)
}
function Post-Msg([IntPtr]$Hwnd, [uint32]$Msg, [int64]$Wp = 0, [int64]$Lp = 0) {
    [void][NativeFootprint]::PostMessage($Hwnd, $Msg, [IntPtr]$Wp, [IntPtr]$Lp)
}
function Query-State([IntPtr]$Ui) {
    [void](Send-Msg $Ui $WM_APP_UI_PREVIEW $CMD_QUERY 0)
    return [NativeFootprint]::Text($Ui)
}
function Get-PrivateWorkingSet([int]$ProcessId) {
    try {
        $cim = Get-CimInstance -ClassName Win32_PerfFormattedData_PerfProc_Process -Filter ("IDProcess = {0}" -f $ProcessId) -ErrorAction Stop
        if ($cim) { return [int64]$cim.WorkingSetPrivate }
    } catch { }
    return $null
}
function Get-Snapshot([int]$ProcessId, [string]$Label) {
    $m = [NativeFootprint]::ReadMetrics($ProcessId)
    $pws = Get-PrivateWorkingSet $ProcessId
    $p = Get-Process -Id $ProcessId
    $row = [PSCustomObject]@{
        State = $Label
        WorkingSetBytes = [int64]$m.WorkingSet
        PrivateBytes = [int64]$m.PrivateBytes
        PrivateWorkingSetBytes = $pws
        PeakWorkingSetBytes = [int64]$m.PeakWorkingSet
        GdiObjects = [int]$m.Gdi
        UserObjects = [int]$m.User
        Handles = [int]$m.Handles
        Threads = $p.Threads.Count
    }
    $ws = "n/a"
    if ($null -ne $pws) { $ws = "{0:N0} KiB ({1:N2} MiB)" -f ($pws / 1024), ($pws / 1MB) }
    Write-Host ("{0,-28} WS {1,8:N0} KiB  Private {2,8:N0} KiB  PrivateWS {3}  GDI {4}  USER {5}  Handles {6}  Threads {7}" -f $Label, ($row.WorkingSetBytes / 1024), ($row.PrivateBytes / 1024), $ws, $row.GdiObjects, $row.UserObjects, $row.Handles, $row.Threads)
    return $row
}
function Measure-IdleCpu($Process, [string]$Label, [int]$Seconds = 3) {
    $Process.Refresh()
    $before = $Process.TotalProcessorTime
    Start-Sleep -Seconds $Seconds
    $Process.Refresh() | Out-Null
    $elapsedMs = ($Process.TotalProcessorTime - $before).TotalMilliseconds
    $percent = $elapsedMs / ($Seconds * 1000.0) * 100.0
    Write-Host ("{0,-28} CPU {1,7:F3}% of one core over {2}s ({3:N1} ms CPU)" -f $Label, $percent, $Seconds, $elapsedMs)
    return [PSCustomObject]@{
        Percent = $percent
        SampleSeconds = $Seconds
        CpuMilliseconds = $elapsedMs
    }
}
function Save-Shot([IntPtr]$Hwnd, [string]$Name) {
    $r = New-Object NativeFootprint+RECT
    [void][NativeFootprint]::GetWindowRect($Hwnd, [ref]$r)
    $w = $r.Right - $r.Left; $h = $r.Bottom - $r.Top
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc()
    $ok = [NativeFootprint]::PrintWindow($Hwnd, $dc, 2)
    $g.ReleaseHdc($dc); $g.Dispose()
    $bmp.Save((Join-Path $OutDir $Name), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    Assert-True ([bool]$ok) "captured $Name"
}

$rows = New-Object System.Collections.Generic.List[object]
$sw = [System.Diagnostics.Stopwatch]::StartNew()
$proc = Start-Process -FilePath $Exe -ArgumentList "--ui-preview --preview-silent" -PassThru -WindowStyle Hidden
try {
    $procId = [int]$proc.Id
    $ctrl = [IntPtr]::Zero
    $deadline = (Get-Date).AddSeconds(8)
    do {
        $cs = [NativeFootprint]::TopLevel([uint32]$procId, "DrcomNativeController", $false)
        if ($cs.Length -gt 0) { $ctrl = $cs[0]; break }
        Start-Sleep -Milliseconds 10
    } while ((Get-Date) -lt $deadline)
    $sw.Stop()
    if ($ctrl -eq [IntPtr]::Zero) { throw "silent controller did not start" }
    Write-Host ("silent-start controller handshake: {0:F1} ms (external observation)" -f $sw.Elapsed.TotalMilliseconds)
    Start-Sleep -Milliseconds 900
    $mains = [NativeFootprint]::TopLevel([uint32]$procId, "DrcomNativeMainWnd", $false)
    Assert-True ($mains.Length -eq 0) "silent start creates no main window (visible or hidden)"
    Assert-True (!$proc.HasExited) "silent start keeps the controller process alive"
    $rows.Add((Get-Snapshot $procId "silent-controller-only"))
    $silentCpu = Measure-IdleCpu $proc "silent-controller-only" 3

    # Open on demand from the hidden controller and time until the first frame is responsive.
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    Post-Msg $ctrl $WM_APP_OPEN 0
    $ui = [IntPtr]::Zero
    $deadline = (Get-Date).AddSeconds(8)
    do {
        $ws = [NativeFootprint]::TopLevel([uint32]$procId, "DrcomNativeMainWnd", $true)
        if ($ws.Length -gt 0) { $ui = $ws[0]; break }
        Start-Sleep -Milliseconds 5
    } while ((Get-Date) -lt $deadline)
    if ($ui -eq [IntPtr]::Zero) { throw "on-demand main window did not open" }
    $state = Query-State $ui
    $sw.Stop()
    Write-Host ("on-demand open to responsive first frame: {0:F1} ms (external observation)" -f $sw.Elapsed.TotalMilliseconds)
    Assert-True ($state -match "link=Offline;page=0;") "on-demand window is responsive with restored simulated state"
    Start-Sleep -Milliseconds 500
    $open = Get-Snapshot $procId "light-window-open"
    $rows.Add($open)
    Save-Shot $ui "footprint-window-open.png"
    $openCpu = Measure-IdleCpu $proc "light-window-open" 3

    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_TOGGLE_TRAY 1
    Start-Sleep -Milliseconds 250
    Post-Msg $ui $WM_CLOSE 0
    $deadline = (Get-Date).AddSeconds(4)
    do {
        $ws = [NativeFootprint]::TopLevel([uint32]$procId, "DrcomNativeMainWnd", $false)
        if ($ws.Length -eq 0) { break }
        Start-Sleep -Milliseconds 5
    } while ((Get-Date) -lt $deadline)
    Start-Sleep -Milliseconds 250
    $ws = [NativeFootprint]::TopLevel([uint32]$procId, "DrcomNativeMainWnd", $false)
    Assert-True ($ws.Length -eq 0) "close-to-tray destroyed the main window"
    Assert-True (!$proc.HasExited) "controller stays alive after close-to-tray"
    $closed = Get-Snapshot $procId "controller-only-after-close"
    $rows.Add($closed)
    $closedCpu = Measure-IdleCpu $proc "controller-only-after-close" 3
    Assert-True ($closed.GdiObjects -lt $open.GdiObjects) "closing the window releases its GDI objects"
    Assert-True ($closed.PrivateBytes -lt $open.PrivateBytes) "closing the window releases its private commit"
    Assert-True ($open.WorkingSetBytes -lt 40MB) "window-open working set is below 40 MiB in the release preview harness"

    $rows | Export-Csv -NoTypeInformation -Encoding UTF8 (Join-Path $OutDir "footprint.csv")
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add("exe=$Exe")
    $lines.Add(("exe_bytes=" + (Get-Item -LiteralPath $Exe).Length))
    foreach ($cpu in @(
        @{ Name = "silent-controller-only"; Data = $silentCpu },
        @{ Name = "light-window-open"; Data = $openCpu },
        @{ Name = "controller-only-after-close"; Data = $closedCpu }
    )) {
        $lines.Add(("cpu state={0} percent_of_one_core={1:F3} sample_seconds={2} cpu_ms={3:F1}" -f $cpu.Name, $cpu.Data.Percent, $cpu.Data.SampleSeconds, $cpu.Data.CpuMilliseconds))
    }
    foreach ($r in $rows) {
        $lines.Add(("state={0} working_set_bytes={1} private_bytes={2} private_ws_bytes={3} peak_ws_bytes={4} gdi={5} user={6} handles={7} threads={8}" -f $r.State, $r.WorkingSetBytes, $r.PrivateBytes, $r.PrivateWorkingSetBytes, $r.PeakWorkingSetBytes, $r.GdiObjects, $r.UserObjects, $r.Handles, $r.Threads))
    }
    $lines | Set-Content -Encoding UTF8 (Join-Path $OutDir "footprint.txt")

    Post-Msg $ctrl $WM_CLOSE 0
    if (!$proc.WaitForExit(4000)) { throw "controller did not exit cleanly" }
    Write-Host ("FOOTPRINT PASSED: {0} assertions" -f $passed)
}
finally {
    if ($proc -and !$proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
}
