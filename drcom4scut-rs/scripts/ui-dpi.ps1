# Reproducible simulated DPI / work-area layout test for the native preview.
# Exercises the same relayout path used by WM_DPICHANGED via preview-only
# commands; it does not change the real display configuration.
#
# Usage:
#   powershell -NoProfile -File scripts\ui-dpi.ps1 [-Exe <ui_preview.exe>] [-OutDir <dir>] [-CheckCursor]
# CheckCursor moves only the preview window under a stationary desktop pointer.
param(
    [string]$Exe = "",
    [string]$OutDir = "",
    [switch]$CheckCursor
)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class NativeDpi {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumProc cb, IntPtr lp);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hwnd, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendMessageBuf(IntPtr hwnd, uint msg, IntPtr wp, StringBuilder lp);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] public struct CURSORINFO {
        public int Size, Flags;
        public IntPtr Cursor;
        public POINT Position;
    }
    [DllImport("user32.dll", SetLastError=true)] public static extern bool GetCursorInfo(ref CURSORINFO info);
    [DllImport("user32.dll")] public static extern IntPtr LoadCursorW(IntPtr instance, IntPtr id);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT point);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT point);
    [DllImport("user32.dll")] public static extern bool IsChild(IntPtr parent, IntPtr window);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int w, int h, int flags);

    public static bool CheckCursor(IntPtr ui, int x, int y, int expected) {
        var ci = new CURSORINFO();
        var desired = LoadCursorW(IntPtr.Zero, (IntPtr)expected);
        for (int attempt = 0; attempt < 10; attempt++) {
            POINT p;
            if (!GetCursorPos(out p)) throw new Exception("GetCursorPos failed");
            if (!SetWindowPos(ui, (IntPtr)(-1), p.X - x, p.Y - y, 0, 0, 0x11)) throw new Exception("SetWindowPos failed");
            System.Threading.Thread.Sleep(35);
            var target = WindowFromPoint(p);
            if (target != ui && !IsChild(ui, target)) { Console.WriteLine("Preview obscured at {0},{1} null={2}", x, y, target == IntPtr.Zero); continue; }
            if ((target != ui) != (expected == 32513)) { Console.WriteLine("Unexpected child hit"); continue; }
            // WM_SETCURSOR, HTCLIENT, WM_MOUSEMOVE. No desktop clicks or pointer injection.
            var handled = SendMessage(target, 0x20, target, (IntPtr)0x02000001);
            RECT r;
            ci.Size = Marshal.SizeOf(ci);
            if (GetCursorInfo(ref ci) && GetWindowRect(ui, out r) && ci.Position.X == r.Left + x &&
                ci.Position.Y == r.Top + y && ci.Cursor == desired && desired != IntPtr.Zero) return true;
            GetWindowRect(ui, out r);
            Console.WriteLine("Client {0},{1} cursor {2} expected {3} handled {4}", ci.Position.X - r.Left, ci.Position.Y - r.Top, ci.Cursor, desired, handled);
        }
        return false;
    }

    public static string ClassOf(IntPtr hwnd) {
        var sb = new StringBuilder(256); GetClassName(hwnd, sb, sb.Capacity); return sb.ToString();
    }
    public static IntPtr FindTop(uint pid, string cls, bool visibleOnly) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr h, IntPtr lp) {
            uint p; GetWindowThreadProcessId(h, out p);
            if (p == pid && ClassOf(h) == cls && (!visibleOnly || IsWindowVisible(h))) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static int ChildCount(IntPtr parent, string cls) {
        int n = 0;
        EnumChildWindows(parent, delegate(IntPtr h, IntPtr lp) { if (ClassOf(h) == cls) n++; return true; }, IntPtr.Zero);
        return n;
    }
    public static string Text(IntPtr hwnd) {
        int n = (int)SendMessage(hwnd, 0x000E, IntPtr.Zero, IntPtr.Zero);
        var sb = new StringBuilder(n + 2);
        SendMessageBuf(hwnd, 0x000D, (IntPtr)(n + 1), sb);
        return sb.ToString();
    }
}
"@
[NativeDpi]::SetProcessDPIAware() | Out-Null

$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($Exe)) { $Exe = Join-Path $root "target\x86_64-pc-windows-gnu\release\examples\ui_preview.exe" }
if ([string]::IsNullOrWhiteSpace($OutDir)) { $OutDir = Join-Path $root "screens\dpi" }
$Exe = [System.IO.Path]::GetFullPath($Exe)
$OutDir = [System.IO.Path]::GetFullPath($OutDir)
if (!(Test-Path -LiteralPath $Exe)) { throw "Preview executable not found: $Exe" }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$WM_CLOSE = 0x0010
$WM_APP_PREVIEW = 0x801E
$WM_APP_UI_PREVIEW = 0x8012
$CMD_QUERY = 200
$CMD_SET_DPI = 201
$passed = 0
function Assert-True([bool]$Condition, [string]$Message) {
    if (!$Condition) { throw "ASSERT FAILED: $Message" }
    $script:passed++
    Write-Host ("PASS  {0}" -f $Message)
}
function Send-Msg([IntPtr]$Hwnd, [uint32]$Msg, [int64]$Wp = 0, [int64]$Lp = 0) {
    return [NativeDpi]::SendMessage($Hwnd, $Msg, [IntPtr]$Wp, [IntPtr]$Lp)
}
function Post-Msg([IntPtr]$Hwnd, [uint32]$Msg, [int64]$Wp = 0, [int64]$Lp = 0) {
    [void][NativeDpi]::PostMessage($Hwnd, $Msg, [IntPtr]$Wp, [IntPtr]$Lp)
}
function Query-State([IntPtr]$Ui) {
    [void](Send-Msg $Ui $WM_APP_UI_PREVIEW $CMD_QUERY 0)
    return [NativeDpi]::Text($Ui)
}
function Test-DesktopCursor([IntPtr]$Ui, [int]$Dpi) {
    $s = $Dpi / 96.0
    $left = [int][math]::Floor(102 * $s)
    $right = [int][math]::Floor(287 * $s)
    $arrow = 32512; $text = 32513; $hand = 32649
    $y = [int](206 * $s)
    Assert-True ([NativeDpi]::CheckCursor($Ui, [int](76*$s), $y, $arrow)) "DPI $Dpi password label arrow"
    Assert-True ([NativeDpi]::CheckCursor($Ui, $left, $y, $text)) "DPI $Dpi first password pixel I-beam"
    Assert-True ([NativeDpi]::CheckCursor($Ui, ($left-1), $y, $arrow)) "DPI $Dpi left padding arrow"
    Assert-True ([NativeDpi]::CheckCursor($Ui, ($right-1), $y, $text)) "DPI $Dpi last password pixel I-beam"
    Assert-True ([NativeDpi]::CheckCursor($Ui, $right, $y, $arrow)) "DPI $Dpi right padding arrow"
    Assert-True ([NativeDpi]::CheckCursor($Ui, [int](308*$s), $y, $hand)) "DPI $Dpi eye button hand"
    Assert-True ([NativeDpi]::CheckCursor($Ui, $left, [int](156*$s), $text)) "DPI $Dpi username I-beam"
    [void](Send-Msg $Ui $WM_APP_UI_PREVIEW 10)
    Assert-True ([NativeDpi]::CheckCursor($Ui, [int](310*$s), [int](115*$s), $hand)) "DPI $Dpi switch hand"
    Assert-True ([NativeDpi]::CheckCursor($Ui, [int](100*$s), [int](115*$s), $arrow)) "DPI $Dpi setting label arrow"
    [void](Send-Msg $Ui $WM_APP_UI_PREVIEW 11)
}
function Test-SwitchTargets([IntPtr]$Ui, [int]$Dpi) {
    [void](Send-Msg $Ui $WM_APP_UI_PREVIEW 10)
    $scale = $Dpi / 96.0
    $changes = @('1100', '0000', '0110', '0101')
    for ($i = 0; $i -lt 4; $i++) {
        $top = 104 + 63 * $i
        $y = [int](($top + 11) * $scale) * 65536
        $center = $y + [int](310 * $scale)
        $label = $y + [int](100 * $scale)
        $corner = [int]($top * $scale) * 65536 + [int](290 * $scale)
        $gap = [int](($top - 5) * $scale) * 65536 + [int](310 * $scale)
        foreach ($outside in @($label, $corner, $gap)) {
            [void](Send-Msg $Ui 0x201 1 $outside)
            [void](Send-Msg $Ui 0x202 0 $outside)
            Assert-True ((Query-State $Ui) -match 'page=1;.*toggles=0100;') "DPI $Dpi switch $i ignores non-track point $outside"
        }
        [void](Send-Msg $Ui 0x201 1 $center)
        [void](Send-Msg $Ui 0x202 0 $label)
        Assert-True ((Query-State $Ui) -match 'toggles=0100;') "DPI $Dpi switch $i cancels on release outside"
        foreach ($expected in @($changes[$i], '0100')) {
            [void](Send-Msg $Ui 0x201 1 $center)
            [void](Send-Msg $Ui 0x202 0 $center)
            Assert-True ((Query-State $Ui) -match "toggles=$expected;") "DPI $Dpi switch $i center click produces $expected"
        }
    }
    [void](Send-Msg $Ui $WM_APP_UI_PREVIEW 11)
}
function Get-Rect([IntPtr]$Hwnd) {
    $r = New-Object NativeDpi+RECT
    [void][NativeDpi]::GetWindowRect($Hwnd, [ref]$r)
    return @(($r.Right - $r.Left), ($r.Bottom - $r.Top))
}
function Save-Shot([IntPtr]$Hwnd, [string]$Name) {
    $r = New-Object NativeDpi+RECT
    [void][NativeDpi]::GetWindowRect($Hwnd, [ref]$r)
    $w = $r.Right - $r.Left; $h = $r.Bottom - $r.Top
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc()
    $ok = [NativeDpi]::PrintWindow($Hwnd, $dc, 2)
    $g.ReleaseHdc($dc); $g.Dispose()
    $bmp.Save((Join-Path $OutDir $Name), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    Assert-True ([bool]$ok) ("captured {0} ({1}x{2})" -f $Name, $w, $h)
}
function Start-Preview([string]$Arguments) {
    $p = Start-Process -FilePath $Exe -ArgumentList $Arguments -PassThru -WindowStyle Hidden
    $deadline = (Get-Date).AddSeconds(8)
    do {
        $c = [NativeDpi]::FindTop([uint32]$p.Id, "DrcomNativeController", $false)
        $u = [NativeDpi]::FindTop([uint32]$p.Id, "DrcomNativeMainWnd", $true)
        if ($c -ne [IntPtr]::Zero -and $u -ne [IntPtr]::Zero) { return @($p, $c, $u) }
        Start-Sleep -Milliseconds 40
    } while ((Get-Date) -lt $deadline)
    if (!$p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    throw "preview window did not appear for: $Arguments"
}
function Native-Width([int]$Dpi) { return [int][math]::Round(352.0 * $Dpi / 96.0, [MidpointRounding]::AwayFromZero) }
function Native-Height([int]$Dpi) { return [int][math]::Round(392.0 * $Dpi / 96.0, [MidpointRounding]::AwayFromZero) }

# --- Runtime DPI changes: 100% -> 300% in 25% steps -------------------------
$started = Start-Preview "--ui-preview --preview-state=offline --preview-light --preview-dpi=96 --preview-work=1100x1200"
$proc = $started[0]; $ctrl = $started[1]; $ui = $started[2]
try {
    Start-Sleep -Milliseconds 600
    foreach ($dpi in @(96, 120, 144, 168, 192, 216, 240, 264, 288)) {
        [void](Send-Msg $ui $WM_APP_UI_PREVIEW $CMD_SET_DPI $dpi)
        Start-Sleep -Milliseconds 320
        $state = Query-State $ui
        $rect = Get-Rect $ui
        $ew = Native-Width $dpi; $eh = Native-Height $dpi
        Assert-True ($state -match ("dpi={0};dark=0;.*mask=8226;ulen=12;plen=8" -f $dpi)) ("DPI {0} ({1}%): layout rebuilt and native EDIT content preserved" -f $dpi, [int]($dpi * 100 / 96))
        Assert-True ($rect[0] -eq $ew -and $rect[1] -eq $eh) ("DPI {0}: window is {1}x{2} (expected {3}x{4})" -f $dpi, $rect[0], $rect[1], $ew, $eh)
        Assert-True ([NativeDpi]::ChildCount($ui, "Edit") -eq 2) ("DPI {0}: both native EDIT children still exist" -f $dpi)
        Save-Shot $ui ("dpi-{0}.png" -f $dpi)
        Test-SwitchTargets $ui $dpi
        if ($CheckCursor) { Test-DesktopCursor $ui $dpi }
    }
}
finally {
    if ($proc -and $proc.HasExited) { Write-Host ("Preview exit code: {0}" -f $proc.ExitCode) }
    if ($proc -and !$proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
}

# --- Small work area: effective DPI is reduced proportionally ----------------
$started2 = Start-Preview "--ui-preview --preview-state=offline --preview-dpi=144 --preview-work=400x380"
$proc2 = $started2[0]; $ctrl2 = $started2[1]; $ui2 = $started2[2]
try {
    Start-Sleep -Milliseconds 600
    $state = Query-State $ui2
    $rect = Get-Rect $ui2
    # effective = min(144, floor(400*96/352)=109, floor(380*96/392)=93) = 93
    Assert-True ($state -match "dpi=93;") "small 400x380 work area clamps effective DPI from 144 to 93"
    Assert-True ($rect[0] -eq (Native-Width 93) -and $rect[1] -eq (Native-Height 93)) ("small work area window fits at {0}x{1}" -f $rect[0], $rect[1])
    Assert-True ($rect[0] -le 400 -and $rect[1] -le 380) "scaled window fits inside the simulated small work area"
    Save-Shot $ui2 "small-work-400x380.png"
    Test-SwitchTargets $ui2 93
    if ($CheckCursor) { Test-DesktopCursor $ui2 93 }
}
finally {
    if ($proc2 -and !$proc2.HasExited) { Stop-Process -Id $proc2.Id -Force -ErrorAction SilentlyContinue }
}
Write-Host ("DPI PASSED: {0} assertions" -f $passed)
