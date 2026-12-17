# Reproducible 100-cycle UI lifetime stress test for the native preview harness.
# Each cycle closes the main window into the tray preference (destroying the UI)
# and reopens it from the hidden controller. It does not touch the real tray,
# settings, startup task, auth core, or network.
#
# Usage:
#   powershell -NoProfile -File scripts\stress-cycle.ps1 [-Exe <ui_preview.exe>] [-OutDir <dir>] [-Cycles 100]
param(
    [string]$Exe = "",
    [string]$OutDir = "",
    [int]$Cycles = 100
)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
using System.ComponentModel;
public static class NativeStress {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lp);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hwnd, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendMessageBuf(IntPtr hwnd, uint msg, IntPtr wp, StringBuilder lp);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool GetProcessTimes(IntPtr h, out long created, out long exited, out long kernel, out long user);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool GetProcessHandleCount(IntPtr h, out uint count);
    [DllImport("user32.dll")] public static extern uint GetGuiResources(IntPtr h, uint flags);
    [DllImport("psapi.dll", SetLastError = true)] public static extern bool GetProcessMemoryInfo(IntPtr h, ref PROCESS_MEMORY_COUNTERS mc, uint cb);

    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct PROCESS_MEMORY_COUNTERS {
        public uint cb, PageFaultCount;
        public UIntPtr PeakWorkingSetSize, WorkingSetSize;
        public UIntPtr QuotaPeakPagedPoolUsage, QuotaPagedPoolUsage;
        public UIntPtr QuotaPeakNonPagedPoolUsage, QuotaNonPagedPoolUsage;
        public UIntPtr PagefileUsage, PeakPagefileUsage;
        // PROCESS_MEMORY_COUNTERS_EX2, available on recent Windows 10/11.
        public UIntPtr PrivateUsage, PrivateWorkingSetSize;
        public ulong SharedCommitUsage;
    }
    public class ProcMetrics {
        public ulong WorkingSet, PeakWorkingSet, PrivateBytes;
        public ulong? PrivateWorkingSet;
        public long Cpu100ns;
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
            bool ex2 = GetProcessMemoryInfo(h, ref mc, mc.cb);
            if (!ex2) {
                mc.cb = (uint)Marshal.OffsetOf(typeof(PROCESS_MEMORY_COUNTERS), "PrivateUsage").ToInt32();
                if (!GetProcessMemoryInfo(h, ref mc, mc.cb)) throw new Win32Exception(Marshal.GetLastWin32Error());
            }
            var m = new ProcMetrics();
            if (ex2 && mc.cb == (uint)Marshal.SizeOf(typeof(PROCESS_MEMORY_COUNTERS)))
                m.PrivateWorkingSet = mc.PrivateWorkingSetSize.ToUInt64();
            long created, exited, kernel, user;
            if (!GetProcessTimes(h, out created, out exited, out kernel, out user)) throw new Win32Exception(Marshal.GetLastWin32Error());
            m.Cpu100ns = kernel + user;
            m.WorkingSet = (ulong)mc.WorkingSetSize.ToUInt64();
            m.PeakWorkingSet = (ulong)mc.PeakWorkingSetSize.ToUInt64();
            m.PrivateBytes = (ulong)mc.PagefileUsage.ToUInt64();
            m.Gdi = GetGuiResources(h, 0);
            m.User = GetGuiResources(h, 1);
            uint handles;
            if (!GetProcessHandleCount(h, out handles)) throw new Win32Exception(Marshal.GetLastWin32Error());
            m.Handles = handles;
            return m;
        } finally { CloseHandle(h); }
    }
}
"@
[NativeStress]::SetProcessDPIAware() | Out-Null

$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($Exe)) { $Exe = Join-Path $root "target\x86_64-pc-windows-gnu\release\examples\ui_preview.exe" }
if ([string]::IsNullOrWhiteSpace($OutDir)) { $OutDir = Join-Path $root "screens\perf" }
$Exe = [System.IO.Path]::GetFullPath($Exe)
$OutDir = [System.IO.Path]::GetFullPath($OutDir)
if (!(Test-Path -LiteralPath $Exe)) { throw "Preview executable not found: $Exe" }
if ($Cycles -lt 1) { throw "Cycles must be positive" }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$WM_CLOSE = 0x0010
$WM_APP_OPEN = 0x800A
$WM_APP_PREVIEW = 0x801E
$WM_APP_UI_PREVIEW = 0x8012
$CMD_TOGGLE_TRAY = 103
$CMD_QUERY = 200

function Send-Msg([IntPtr]$Hwnd, [uint32]$Msg, [int64]$Wp = 0, [int64]$Lp = 0) {
    return [NativeStress]::SendMessage($Hwnd, $Msg, [IntPtr]$Wp, [IntPtr]$Lp)
}
function Post-Msg([IntPtr]$Hwnd, [uint32]$Msg, [int64]$Wp = 0, [int64]$Lp = 0) {
    [void][NativeStress]::PostMessage($Hwnd, $Msg, [IntPtr]$Wp, [IntPtr]$Lp)
}
function Query-State([IntPtr]$Ui) {
    [void](Send-Msg $Ui $WM_APP_UI_PREVIEW $CMD_QUERY 0)
    return [NativeStress]::Text($Ui)
}
function Wait-Main([uint32]$ProcessId) {
    $deadline = (Get-Date).AddSeconds(8)
    do {
        $h = [NativeStress]::TopLevel($ProcessId, "DrcomNativeMainWnd", $true)
        if ($h.Length -gt 0) { return $h[0] }
        Start-Sleep -Milliseconds 15
    } while ((Get-Date) -lt $deadline)
    return [IntPtr]::Zero
}
function Get-ThreadCount([int]$ProcessId) {
    $p = Get-Process -Id $ProcessId
    return $p.Threads.Count
}
function Get-PrivateWorkingSet([int]$ProcessId) {
    try {
        $cim = Get-CimInstance -ClassName Win32_PerfFormattedData_PerfProc_Process -Filter ("IDProcess = {0}" -f $ProcessId) -ErrorAction Stop
        if ($cim) { return [int64]$cim.WorkingSetPrivate }
    } catch { }
    return $null
}
function Get-Snapshot([int]$ProcessId, [string]$Label) {
    $m = [NativeStress]::ReadMetrics($ProcessId)
    $pws = $m.PrivateWorkingSet
    if ($null -eq $pws) { $pws = Get-PrivateWorkingSet $ProcessId }
    return [PSCustomObject]@{
        Label = $Label
        WorkingSet = [int64]$m.WorkingSet
        PrivateBytes = [int64]$m.PrivateBytes
        PrivateWorkingSet = $pws
        PeakWorkingSet = [int64]$m.PeakWorkingSet
        Gdi = [int]$m.Gdi
        User = [int]$m.User
        Handles = [int]$m.Handles
        Threads = (Get-ThreadCount $ProcessId)
        Cpu100ns = $m.Cpu100ns
        MainWindows = [NativeStress]::TopLevel([uint32]$ProcessId, 'DrcomNativeMainWnd', $false).Length
    }
}
function Save-Shot([IntPtr]$Hwnd, [string]$Name) {
    $r = New-Object NativeStress+RECT
    [void][NativeStress]::GetWindowRect($Hwnd, [ref]$r)
    $w = $r.Right - $r.Left; $h = $r.Bottom - $r.Top
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc()
    $ok = [NativeStress]::PrintWindow($Hwnd, $dc, 2)
    $g.ReleaseHdc($dc); $g.Dispose()
    $bmp.Save((Join-Path $OutDir $Name), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    if (!$ok) { throw "PrintWindow failed for $Name" }
}
function Get-Stats([double[]]$Values) {
    if ($Values.Count -eq 0) { return @{ Min = 0; Median = 0; P95 = 0; Max = 0; Mean = 0 } }
    $sorted = @($Values | Sort-Object)
    $n = $sorted.Count
    $median = if ($n % 2 -eq 1) { $sorted[($n - 1) / 2] } else { ($sorted[$n / 2 - 1] + $sorted[$n / 2]) / 2 }
    $p95 = $sorted[[int][math]::Ceiling(0.95 * $n) - 1]
    $sum = 0.0; foreach ($v in $sorted) { $sum += $v }
    return @{ Min = $sorted[0]; Median = $median; P95 = $p95; Max = $sorted[$n - 1]; Mean = $sum / $n }
}

$proc = Start-Process -FilePath $Exe -ArgumentList "--ui-preview --preview-state=offline" -PassThru -WindowStyle Hidden
try {
    $procId = [int]$proc.Id
    $ctrl = [IntPtr]::Zero
    $deadline = (Get-Date).AddSeconds(8)
    do {
        $cs = [NativeStress]::TopLevel([uint32]$procId, "DrcomNativeController", $false)
        if ($cs.Length -gt 0) { $ctrl = $cs[0]; break }
        Start-Sleep -Milliseconds 30
    } while ((Get-Date) -lt $deadline)
    if ($ctrl -eq [IntPtr]::Zero) { throw "controller window not found" }
    $ui = Wait-Main ([uint32]$procId)
    if ($ui -eq [IntPtr]::Zero) { throw "main window not found" }
    Start-Sleep -Milliseconds 700

    # Enable close-to-tray in the simulated settings only.
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_TOGGLE_TRAY 1
    Start-Sleep -Milliseconds 250
    $state = Query-State $ui
    if ($state -notmatch "toggles=0101") { throw "failed to enable simulated tray preference: $state" }

    $snapshots = New-Object System.Collections.Generic.List[object]
    $snapshots.Add((Get-Snapshot $procId "ui-open-before-cycles"))
    Save-Shot $ui "cycle-000-open.png"

    $rows = New-Object System.Collections.Generic.List[object]
    $closeTimes = New-Object System.Collections.Generic.List[double]
    $openTimes = New-Object System.Collections.Generic.List[double]
    $failures = 0
    for ($i = 1; $i -le $Cycles; $i++) {
        $old = $ui
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        Post-Msg $old $WM_CLOSE 0
        $deadline = (Get-Date).AddSeconds(4)
        while ([NativeStress]::IsWindow($old) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 2 }
        $sw.Stop()
        $closeMs = $sw.Elapsed.TotalMilliseconds
        if ([NativeStress]::IsWindow($old)) { throw "cycle ${i}: main window was not destroyed" }
        $closed = [NativeStress]::ReadMetrics($procId)
        $closedThreads = Get-ThreadCount $procId
        $closedCount = [NativeStress]::TopLevel([uint32]$procId, "DrcomNativeMainWnd", $false).Length

        $sw.Restart()
        Post-Msg $ctrl $WM_APP_OPEN 0
        $new = Wait-Main ([uint32]$procId)
        if ($new -eq [IntPtr]::Zero) { throw "cycle ${i}: reopened main window did not appear" }
        # A synchronous diagnostic query returns only after reveal_ui has finished
        # and the new UI thread is pumping messages, so the next close is timed
        # while the window is fully alive and uncloaked.
        [void](Query-State $new)
        $sw.Stop()
        $openMs = $sw.Elapsed.TotalMilliseconds
        $openCount = [NativeStress]::TopLevel([uint32]$procId, "DrcomNativeMainWnd", $false).Length
        if ($openCount -ne 1) { throw "cycle ${i}: expected exactly one main window, found $openCount" }
        $opened = [NativeStress]::ReadMetrics($procId)
        $openedThreads = Get-ThreadCount $procId

        if ($closedCount -ne 0) { $failures++ }
        $closeTimes.Add($closeMs); $openTimes.Add($openMs)
        $rows.Add([PSCustomObject]@{
            cycle = $i
            close_ms = [math]::Round($closeMs, 3)
            open_ms = [math]::Round($openMs, 3)
            ws_open_bytes = [int64]$opened.WorkingSet
            private_open_bytes = [int64]$opened.PrivateBytes
            private_ws_open_bytes = $opened.PrivateWorkingSet
            cpu_open_100ns = $opened.Cpu100ns
            gdi_open = [int]$opened.Gdi
            user_open = [int]$opened.User
            handles_open = [int]$opened.Handles
            threads_open = $openedThreads
            ws_closed_bytes = [int64]$closed.WorkingSet
            private_closed_bytes = [int64]$closed.PrivateBytes
            private_ws_closed_bytes = $closed.PrivateWorkingSet
            cpu_closed_100ns = $closed.Cpu100ns
            gdi_closed = [int]$closed.Gdi
            user_closed = [int]$closed.User
            handles_closed = [int]$closed.Handles
            threads_closed = $closedThreads
            main_count_after_close = $closedCount
            main_count_after_open = $openCount
        })
        if ($i -eq 1 -or $i -eq $Cycles -or $i % 25 -eq 0) {
            Write-Host ("cycle {0,3}: close {1,6:F2} ms  open {2,6:F2} ms  WS(open/closed) {3}/{4} KiB  GDI(open/closed) {5}/{6}  USER {7}/{8}  handles {9}/{10}" -f $i, $closeMs, $openMs, [int]($opened.WorkingSet / 1024), [int]($closed.WorkingSet / 1024), $opened.Gdi, $closed.Gdi, $opened.User, $closed.User, $opened.Handles, $closed.Handles)
        }
        $ui = $new
    }
    Start-Sleep -Milliseconds 250
    if (![NativeStress]::IsWindow($ui)) { throw "final reopened window is not alive" }
    $state = Query-State $ui
    if ($state -notmatch "link=Offline;page=0;.*toggles=0101;.*ulen=12;plen=8") { throw "post-stress state mismatch: $state" }
    $snapshots.Add((Get-Snapshot $procId "ui-open-after-$Cycles-cycles"))
    Save-Shot $ui ('cycle-{0:D3}-open.png' -f $Cycles)

    # Close one last time and inspect the controller-only footprint.
    Post-Msg $ui $WM_CLOSE 0
    $deadline = (Get-Date).AddSeconds(4)
    while ([NativeStress]::IsWindow($ui) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 5 }
    if ([NativeStress]::IsWindow($ui)) { throw "final close to tray failed" }
    Start-Sleep -Milliseconds 120
    $snapshots.Add((Get-Snapshot $procId "controller-only-after-cycles"))
    if ($proc.HasExited) { throw "process exited unexpectedly during close-to-tray" }

    # Clean shutdown through the controller.
    Post-Msg $ctrl $WM_CLOSE 0
    if (!$proc.WaitForExit(4000)) { throw "controller did not exit cleanly" }

    $rows | Export-Csv -NoTypeInformation -Encoding UTF8 (Join-Path $OutDir "cycles.csv")
    $snapshots | Export-Csv -NoTypeInformation -Encoding UTF8 (Join-Path $OutDir "snapshots.csv")
    $cs = Get-Stats $closeTimes.ToArray()
    $os = Get-Stats $openTimes.ToArray()
    $firstClosed = $rows[0]
    $lastClosed = $rows[$rows.Count - 1]
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add(("exe=" + [IO.Path]::GetFileName($Exe)))
    $lines.Add(("cycles={0} failures={1}" -f $Cycles, $failures))
    $lines.Add(("close_to_tray_ms min={0:F2} median={1:F2} mean={2:F2} p95={3:F2} max={4:F2}" -f $cs.Min, $cs.Median, $cs.Mean, $cs.P95, $cs.Max))
    $lines.Add(("reopen_ms min={0:F2} median={1:F2} mean={2:F2} p95={3:F2} max={4:F2}" -f $os.Min, $os.Median, $os.Mean, $os.P95, $os.Max))
    foreach ($s in $snapshots) {
        $pws = if ($null -eq $s.PrivateWorkingSet) { "n/a" } else { $s.PrivateWorkingSet.ToString() }
        $lines.Add(("snapshot[{0}] ws={1} private_bytes={2} private_ws={3} gdi={4} user={5} handles={6} threads={7}" -f $s.Label, $s.WorkingSet, $s.PrivateBytes, $pws, $s.Gdi, $s.User, $s.Handles, $s.Threads))
    }
    $lines.Add(("gdi_closed first={0} last={1}; handles_closed first={2} last={3}; user_closed first={4} last={5}" -f $firstClosed.gdi_closed, $lastClosed.gdi_closed, $firstClosed.handles_closed, $lastClosed.handles_closed, $firstClosed.user_closed, $lastClosed.user_closed))
    $lines.Add(("peak_gdi_open/closed={0}/{1}; peak_user_open/closed={2}/{3}; peak_handles_open/closed={4}/{5}; total_cpu_ms={6:F1}" -f `
        ($rows.gdi_open | Measure-Object -Maximum).Maximum, ($rows.gdi_closed | Measure-Object -Maximum).Maximum, `
        ($rows.user_open | Measure-Object -Maximum).Maximum, ($rows.user_closed | Measure-Object -Maximum).Maximum, `
        ($rows.handles_open | Measure-Object -Maximum).Maximum, ($rows.handles_closed | Measure-Object -Maximum).Maximum, `
        (($snapshots[$snapshots.Count - 1].Cpu100ns - $snapshots[0].Cpu100ns) / 10000.0)))
    $lines | Set-Content -Encoding UTF8 (Join-Path $OutDir "summary.txt")
    $lines | ForEach-Object { Write-Host $_ }
    if ($failures -ne 0) { throw "stress failures: $failures" }
    # UI resources must return to the pre-window baseline (allow 1 object of system noise).
    if ($lastClosed.gdi_closed -gt $firstClosed.gdi_closed) { throw "GDI objects did not return to baseline after cycling" }
    if ($lastClosed.handles_closed -gt $firstClosed.handles_closed + 4) { throw "handle count grew beyond tolerance after cycling" }
    Write-Host ("STRESS PASSED: {0} close/reopen cycles" -f $Cycles)
}
finally {
    if ($proc -and !$proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
}
