# Reproducible simulated UI smoke test for the native Win32 client preview.
# It never touches real credentials, the real auth core, the real settings file,
# startup tasks, the tray registration, or any network connection.
#
# Usage:
#   powershell -NoProfile -File scripts\ui-smoke.ps1 [-Exe <ui_preview.exe>] [-OutDir <dir>]
param(
    [string]$Exe = "",
    [string]$OutDir = "",
    [switch]$MeasureSwitches
)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class NativeUi {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumProc cb, IntPtr lp);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hwnd, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern uint RegisterWindowMessage(string name);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hwnd, int cmd);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendMessageBuf(IntPtr hwnd, uint msg, IntPtr wp, StringBuilder lp);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr hwnd, int index);
    [DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(uint tid, ref GUITHREADINFO info);

    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct GUITHREADINFO {
        public uint cbSize, flags;
        public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret;
        public RECT rcCaret;
    }

    public static string ClassOf(IntPtr hwnd) {
        var sb = new StringBuilder(256);
        GetClassName(hwnd, sb, sb.Capacity);
        return sb.ToString();
    }
    public static IntPtr[] TopLevel(uint pid, string cls, bool visibleOnly) {
        var list = new List<IntPtr>();
        EnumWindows(delegate(IntPtr h, IntPtr lp) {
            uint p; GetWindowThreadProcessId(h, out p);
            if (p == pid && ClassOf(h) == cls && (!visibleOnly || IsWindowVisible(h))) list.Add(h);
            return true;
        }, IntPtr.Zero);
        return list.ToArray();
    }
    public static IntPtr FindTop(uint pid, string cls, bool visibleOnly) {
        var all = TopLevel(pid, cls, visibleOnly);
        return all.Length == 0 ? IntPtr.Zero : all[0];
    }
    public static IntPtr[] Children(IntPtr parent, string cls) {
        var list = new List<IntPtr>();
        EnumChildWindows(parent, delegate(IntPtr h, IntPtr lp) {
            if (ClassOf(h) == cls) list.Add(h);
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
    public static bool IsPassword(IntPtr hwnd) {
        return (((ulong)GetWindowLongPtr(hwnd, -16).ToInt64()) & 0x20UL) != 0;
    }
    public static IntPtr FocusHwnd(IntPtr top) {
        uint pid; uint tid = GetWindowThreadProcessId(top, out pid);
        var info = new GUITHREADINFO();
        info.cbSize = (uint)Marshal.SizeOf(typeof(GUITHREADINFO));
        if (!GetGUIThreadInfo(tid, ref info)) return IntPtr.Zero;
        return info.hwndFocus;
    }
}
"@
[NativeUi]::SetProcessDPIAware() | Out-Null

$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($Exe)) { $Exe = Join-Path $root "target\x86_64-pc-windows-gnu\release\examples\ui_preview.exe" }
if ([string]::IsNullOrWhiteSpace($OutDir)) { $OutDir = Join-Path $root "screens\smoke" }
$Exe = [System.IO.Path]::GetFullPath($Exe)
$OutDir = [System.IO.Path]::GetFullPath($OutDir)
if (!(Test-Path -LiteralPath $Exe)) { throw "Preview executable not found: $Exe" }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$WM_CLOSE = 0x0010
$WM_KEYDOWN = 0x0100
$WM_CHAR = 0x0102
$WM_USER_GETTEXT = 0x000D
$WM_USER_GETTEXTLENGTH = 0x000E
$EM_GETPASSWORDCHAR = 0x00D2
$WM_APP_OPEN = 0x800A
$WM_APP_PREVIEW = 0x801E
$WM_APP_UI_PREVIEW = 0x8012
$WM_USER_DIAG_QUERY = 200
$WM_USER_SET_DPI = 201
$WM_USER_SET_ADAPTER = 202
$CMD_OPEN_SETTINGS = 10
$CMD_MENU_AUTOCLOSE = 12
$CMD_THEME_DARK = 13
$CMD_THEME_LIGHT = 14
$CMD_CLEAR_FIELDS = 16
$CMD_FOCUS_USER = 17
$CMD_FOCUS_PASS = 18
$CMD_TOGGLE_EYE = 19
$CMD_DISCONNECT = 21
$CMD_TOGGLE_SETTING = 100
$VK_TAB = 9
$VK_RETURN = 13
$VK_ESCAPE = 27
$VK_LEFT = 0x25
$VK_RIGHT = 0x27
$BULLET = 0x2022
$passed = 0

function Assert-True([bool]$Condition, [string]$Message) {
    if (!$Condition) { throw "ASSERT FAILED: $Message" }
    $script:passed++
    Write-Host ("PASS  {0}" -f $Message)
}
function Send-Msg([IntPtr]$Hwnd, [uint32]$Msg, [int64]$Wp = 0, [int64]$Lp = 0) {
    return [NativeUi]::SendMessage($Hwnd, $Msg, [IntPtr]$Wp, [IntPtr]$Lp)
}
function Post-Msg([IntPtr]$Hwnd, [uint32]$Msg, [int64]$Wp = 0, [int64]$Lp = 0) {
    [void][NativeUi]::PostMessage($Hwnd, $Msg, [IntPtr]$Wp, [IntPtr]$Lp)
}
function Get-Text([IntPtr]$Hwnd) { return [NativeUi]::Text($Hwnd) }
function Get-Mask([IntPtr]$Pass) { return ((Send-Msg $Pass $EM_GETPASSWORDCHAR).ToInt64() -band 0xffff) }
function Type-Ascii([IntPtr]$Hwnd, [string]$Text) {
    foreach ($ch in $Text.ToCharArray()) {
        [void](Send-Msg $Hwnd $WM_CHAR ([int]$ch) 1)
    }
}
function Wait-Window([uint32]$ProcessId, [string]$Class, [bool]$Visible = $true) {
    $deadline = (Get-Date).AddSeconds(8)
    do {
        $h = [NativeUi]::FindTop($ProcessId, $Class, $Visible)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 40
    } while ((Get-Date) -lt $deadline)
    return [IntPtr]::Zero
}
function Query-State([IntPtr]$Ui, [IntPtr]$Ctrl) {
    # Synchronous UI-thread query: the window writes a non-secret state string to its title.
    [void](Send-Msg $Ui $WM_APP_UI_PREVIEW $WM_USER_DIAG_QUERY 0)
    return [NativeUi]::Text($Ui)
}
function Wait-State([IntPtr]$Ui, [IntPtr]$Ctrl, [string]$Pattern, [int]$TimeoutMs = 5000) {
    $deadline = (Get-Date).AddMilliseconds($TimeoutMs)
    do {
        $s = Query-State $Ui $Ctrl
        if ($s -match $Pattern) { return $s }
        Start-Sleep -Milliseconds 60
    } while ((Get-Date) -lt $deadline)
    throw "State did not match /$Pattern/ within ${TimeoutMs}ms; last state: $s"
}
function Save-Shot([IntPtr]$Hwnd, [string]$Name) {
    $r = New-Object NativeUi+RECT
    [void][NativeUi]::GetWindowRect($Hwnd, [ref]$r)
    $w = $r.Right - $r.Left
    $h = $r.Bottom - $r.Top
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc()
    $ok = [NativeUi]::PrintWindow($Hwnd, $dc, 2)
    $g.ReleaseHdc($dc)
    $g.Dispose()
    $path = Join-Path $OutDir $Name
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    Assert-True ([bool]$ok) ("captured {0} ({1}x{2})" -f $Name, $w, $h)
}
function Click-Client([IntPtr]$Ui, [int]$X, [int]$Y) {
    $xy = $Y*65536 + $X
    [void](Send-Msg $Ui 0x201 1 $xy)
    [void](Send-Msg $Ui 0x202 0 $xy)
}
function Measure-SwitchFrames([IntPtr]$Ui) {
    # Observe pixels from the preview back buffer at 125%, not timer messages.
    [void](Send-Msg $Ui $WM_APP_UI_PREVIEW 10)
    $bmp = New-Object System.Drawing.Bitmap(440,490)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        foreach ($n in 1..6) {
            $seen = @{}
            $clock = [Diagnostics.Stopwatch]::StartNew()
            [void](Send-Msg $Ui $WM_APP_UI_PREVIEW 100 ($n % 2))
            while ($clock.ElapsedMilliseconds -lt 260) {
                $dc = $g.GetHdc()
                $ok = [NativeUi]::PrintWindow($Ui, $dc, 2)
                $g.ReleaseHdc($dc)
                if (!$ok) { throw 'Switch capture failed' }
                $key = $bmp.GetPixel(387,133).ToArgb()
                if (!$seen.ContainsKey($key)) { $seen[$key] = $clock.ElapsedMilliseconds }
                Start-Sleep -Milliseconds 3
            }
            Write-Host ("Switch {0} distinct track colors {1} at ms [{2}]" -f $n, $seen.Count, (($seen.Values | Sort-Object) -join ','))
        }
    } finally { $g.Dispose(); $bmp.Dispose() }
}
function Find-Edits([IntPtr]$Ui) {
    $all = [NativeUi]::Children($Ui, "Edit")
    $user = [IntPtr]::Zero
    $pass = [IntPtr]::Zero
    foreach ($e in $all) {
        if ([NativeUi]::IsPassword($e)) { $pass = $e } else { $user = $e }
    }
    return @($user, $pass)
}

$env:DRCOM_UI_SMOKE_RUN = "1"
$proc = Start-Process -FilePath $Exe -ArgumentList '--ui-preview --preview-state=offline --preview-light --preview-dpi=120 --preview-slow-adapters' -PassThru -WindowStyle Hidden
try {
    $ctrl = Wait-Window ([uint32]$proc.Id) "DrcomNativeController" $false
    $ui = Wait-Window ([uint32]$proc.Id) "DrcomNativeMainWnd" $true
    Assert-True ($ctrl -ne [IntPtr]::Zero -and $ui -ne [IntPtr]::Zero) "preview controller and on-demand main window exist"
    Start-Sleep -Milliseconds 500

    if ($MeasureSwitches) {
        Measure-SwitchFrames $ui
        return
    }
    $edits = Find-Edits $ui
    Assert-True ($edits.Count -eq 2 -and $edits[0] -ne [IntPtr]::Zero -and $edits[1] -ne [IntPtr]::Zero) "two native EDIT controls exist (username and password)"
    $user = $edits[0]; $pass = $edits[1]

    # --- Initial restored state -------------------------------------------------
    $state = Query-State $ui $ctrl
    Write-Host ("state: {0}" -f $state)
    Assert-True ($state -match "link=Offline;page=0;focus=None;toggles=0100;adapter=1;eye=0;keyboard=0;dpi=120;dark=0") "initial simulated state matches restored offline defaults"
    Assert-True ((Get-Text $user) -eq "202612345678") "restored username is present in native EDIT"
    Assert-True ($state -match "ulen=12;plen=8") "in-process diagnostic reports restored field lengths (password value not logged)"
    Assert-True ((Get-Mask $pass) -eq $BULLET) "password EDIT uses U+2022 masking by default"
    Save-Shot $ui "01-initial.png"

    # --- Password reveal preserves text and selection --------------------------
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_TOGGLE_EYE 0
    Start-Sleep -Milliseconds 180
    Assert-True ((Get-Mask $pass) -eq 0) "reveal removes password mask from native EDIT"
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "eye=1" -and $state -match "plen=8") "reveal keeps the synthetic password text intact and reports eye state"
    Save-Shot $ui "02-password-revealed.png"
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_TOGGLE_EYE 0
    Start-Sleep -Milliseconds 180
    Assert-True ((Get-Mask $pass) -eq $BULLET) "hiding restores password mask"

    # --- Typing, Tab traversal, keyboard activation on the eye ------------------
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_CLEAR_FIELDS 0
    Start-Sleep -Milliseconds 150
    $state = Query-State $ui $ctrl
    Assert-True ((Get-Text $user) -eq "" -and $state -match "ulen=0;plen=0") "clear command empties both native EDIT controls"
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_FOCUS_USER 0
    Start-Sleep -Milliseconds 150
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "focus=User;") "focus starts on the username edit control"
    Assert-True ([NativeUi]::FocusHwnd($ui) -eq $user) "Win32 keyboard focus is on the username EDIT"
    Type-Ascii $user "abc123"
    Assert-True ((Get-Text $user) -eq "abc123") "WM_CHAR typing reaches native username EDIT"
    [void](Send-Msg $user $WM_KEYDOWN $VK_TAB 0)
    Start-Sleep -Milliseconds 150
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "focus=Pass;") "Tab from username moves focus to password"
    Assert-True ([NativeUi]::FocusHwnd($ui) -eq $pass) "Win32 keyboard focus is on the password EDIT after Tab"
    Type-Ascii $pass "test-pass"
    $state = Query-State $ui $ctrl
    Assert-True (($state -match "plen=9") -and (Get-Mask $pass) -eq $BULLET) "synthetic password typing reaches masked native EDIT (length 9, value not logged)"
    [void](Send-Msg $pass $WM_KEYDOWN $VK_TAB 0)
    Start-Sleep -Milliseconds 150
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "focus=Eye;") "Tab from password moves focus to the custom reveal control"
    Assert-True ([NativeUi]::FocusHwnd($ui) -eq $ui) "custom control receives keyboard focus on the main window"
    Save-Shot $ui "03-keyboard-focus-eye.png"
    [void](Send-Msg $ui $WM_KEYDOWN $VK_RETURN 0)
    Start-Sleep -Milliseconds 150
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "eye=1" -and (Get-Mask $pass) -eq 0) "Enter on focused eye control reveals password"
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_TOGGLE_EYE 0
    Start-Sleep -Milliseconds 180
    Assert-True ((Get-Mask $pass) -eq $BULLET) "password is masked again before connecting"
    [void](Send-Msg $ui $WM_APP_UI_PREVIEW $CMD_TOGGLE_EYE 0)
    Assert-True ((Get-Mask $pass) -eq 0) 'password is revealed immediately before submission'

    # --- Adapter availability: unavailable adapter reaches Waiting ---------------
    [void](Send-Msg $ui $WM_APP_UI_PREVIEW $WM_USER_SET_ADAPTER 2)
    Start-Sleep -Milliseconds 150
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "adapter=2") "adapter selection can be changed to the second entry"
    Save-Shot $ui "04-adapter-down-selected.png"
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_FOCUS_PASS 0
    Start-Sleep -Milliseconds 120
    [void](Send-Msg $pass $WM_KEYDOWN $VK_RETURN 0)   # native EDIT Enter -> WM_APP_CONNECT
    [void](Send-Msg $pass $WM_KEYDOWN $VK_RETURN 0)   # duplicate queued connect must not cancel
    $state = Wait-State $ui $ctrl "link=Connecting" 2000
    Assert-True ((Get-Mask $pass) -eq $BULLET -and $state -match 'eye=0') 'submission masks the same EDIT; duplicate Enter is idempotent'
    Save-Shot $ui "05-connecting.png"
    $state = Wait-State $ui $ctrl "link=Waiting" 4000
    Assert-True ($true) "Enter submits simulated connect; down adapter settles in Waiting (link=Waiting)"
    Assert-True ($state -match "toggles=0100") "adapter state change does not alter preference toggles"
    Save-Shot $ui "06-waiting.png"

    # --- Back to an available adapter: connect reaches simulated Online ----------
    [void](Send-Msg $ui $WM_APP_UI_PREVIEW $WM_USER_SET_ADAPTER 1)
    Start-Sleep -Milliseconds 150
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "adapter=1") "adapter selection can return to the available first entry"
    # While active, Enter on the main window is not routed by the EDIT; explicitly focus
    # password only if visible, otherwise use the preview action command.
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_DISCONNECT 0
    $state = Wait-State $ui $ctrl "link=Offline" 2000
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_FOCUS_PASS 0
    Start-Sleep -Milliseconds 120
    [void](Send-Msg $pass $WM_KEYDOWN $VK_RETURN 0)
    $state = Wait-State $ui $ctrl "link=Connecting" 2000
    Save-Shot $ui "07-connecting-available.png"
    $state = Wait-State $ui $ctrl "link=Online" 5000
    Assert-True ($true) "available adapter settles in simulated Online (link=Online)"
    Assert-True ($state -match "toggles=0100;adapter=1") "simulated Online keeps selected adapter and toggles"
    Save-Shot $ui "08-online.png"
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "link=Online;page=0;focus=") "live view is on the main page"

    # --- Disconnect returns to the form with the edited draft -------------------
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_DISCONNECT 0
    $state = Wait-State $ui $ctrl "link=Offline" 2000
    Start-Sleep -Milliseconds 180
    Assert-True ((Get-Text $user) -eq "abc123") "edited username survives connect/disconnect"
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "plen=9") "edited synthetic password survives connect/disconnect (length 9, value not logged)"
    Assert-True ((Get-Mask $pass) -eq $BULLET -and $state -match 'eye=0') 'disconnect returns to a masked native EDIT'
    Save-Shot $ui "09-after-disconnect.png"

    # --- Adapter dropdown inside the fixed window ---------------------------------
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Click-Client $ui 205 320
    $state = Query-State $ui $ctrl
    Write-Host ("Dropdown click and state query {0:F2} ms" -f $clock.Elapsed.TotalMilliseconds)
    Assert-True ($state -match 'menu=1;.*cards=2;') 'cached dropdown opens before the delayed scan finishes'
    Save-Shot $ui '09a-dropdown.png'
    [void](Wait-State $ui $ctrl 'menu=1;.*cards=6;' 2000)
    [void](Send-Msg $ui $WM_KEYDOWN 0x23)
    Save-Shot $ui '09b-dropdown-long.png'
    [void](Send-Msg $ui $WM_KEYDOWN 0x0D)
    Assert-True ((Query-State $ui $ctrl) -match 'adapter=6;.*menu=0;') 'End reaches the last newly discovered adapter'
    Click-Client $ui 205 320
    [void](Send-Msg $ui 0x020A (480 * 65536))
    Click-Client $ui 160 375
    Assert-True ((Query-State $ui $ctrl) -match 'adapter=0;.*menu=0;') 'wheel scrolls to automatic selection'
    Click-Client $ui 205 320
    [void](Send-Msg $ui $WM_KEYDOWN 0x28)
    [void](Send-Msg $ui $WM_KEYDOWN 0x28)
    [void](Send-Msg $ui $WM_KEYDOWN 0x0D)
    Assert-True ((Query-State $ui $ctrl) -match 'adapter=2;.*menu=0;') 'Down and Enter select the next adapter'
    Click-Client $ui 205 320
    Click-Client $ui 160 415
    Assert-True ((Query-State $ui $ctrl) -match 'adapter=1;.*menu=0;') 'mouse selection uses the visible row'
    Click-Client $ui 205 320
    Click-Client $ui 90 120
    Assert-True ((Query-State $ui $ctrl) -match 'adapter=1;.*menu=0;') 'outside click dismisses without selecting'
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_MENU_AUTOCLOSE 0
    Start-Sleep -Milliseconds 500
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "link=Offline;.*menu=0;") "adapter dropdown auto-closes and UI stays responsive"
    Assert-True (!$proc.HasExited) "process remains alive after popup menu"

    # --- Runtime theme switch (simulated) ---------------------------------------
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_THEME_DARK 0
    Start-Sleep -Milliseconds 220
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "dark=1") "runtime theme command switches to dark appearance"
    Save-Shot $ui "10-dark.png"
    Click-Client $ui 205 320
    Save-Shot $ui '10a-dropdown-dark.png'
    [void](Send-Msg $ui $WM_KEYDOWN $VK_ESCAPE)
    Assert-True ((Query-State $ui $ctrl) -match 'adapter=1;.*menu=0;') 'Escape dismisses the dropdown only'
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_THEME_LIGHT 0
    Start-Sleep -Milliseconds 220
    $state = Query-State $ui $ctrl
    Assert-True ($state -match "dark=0") "runtime theme command switches back to light appearance"

    # --- Settings page, keyboard switches, Escape returns ------------------------
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_OPEN_SETTINGS 0
    $state = Wait-State $ui $ctrl "page=1" 2000
    Assert-True ($state -match "focus=Settings") "opening preferences lands on back button"
    Start-Sleep -Milliseconds 250
    [void](Send-Msg $ui $WM_KEYDOWN $VK_TAB 0)
    $state = Wait-State $ui $ctrl "focus=Toggle\(0\)" 1500
    [void](Send-Msg $ui $WM_KEYDOWN $VK_RIGHT 0)
    $state = Wait-State $ui $ctrl "toggles=1100" 1500
    Assert-True ($true) "Right arrow on focused Toggle(0) enables auto-login"
    [void](Send-Msg $ui $WM_KEYDOWN $VK_LEFT 0)
    $state = Wait-State $ui $ctrl "toggles=0100" 1500
    Assert-True ($true) "Left arrow on focused Toggle(0) disables auto-login"
    [void](Send-Msg $ui $WM_KEYDOWN $VK_TAB 0)  # Toggle(1)
    [void](Send-Msg $ui $WM_KEYDOWN $VK_TAB 0)  # Toggle(2)
    [void](Send-Msg $ui $WM_KEYDOWN $VK_TAB 0)  # Toggle(3)
    $state = Wait-State $ui $ctrl "focus=Toggle\(3\)" 1500
    [void](Send-Msg $ui $WM_KEYDOWN $VK_RIGHT 0)
    $state = Wait-State $ui $ctrl "toggles=0101" 1500
    Assert-True ($true) "Right arrow on focused Toggle(3) enables close-to-tray"
    $moving = $state -match 'timer=1'
    Start-Sleep -Milliseconds 300
    $state = Query-State $ui $ctrl
    Assert-True ($state -match 'timer=0;') 'switch timer stops at rest'
    if ($moving) {
        Assert-True ($state -match 'frames=(\d+);' -and [int]$Matches[1] -gt 1) 'switch animation produces intermediate frames'
    }
    Save-Shot $ui "11-settings-tray-on.png"
    [void](Send-Msg $ui $WM_KEYDOWN $VK_ESCAPE 0)
    $state = Wait-State $ui $ctrl "page=0" 1500
    Assert-True ($true) "Escape on preferences returns to main page without closing"

    # --- Single live window: repeated open request reuses the same HWND ----------
    Post-Msg $ctrl $WM_APP_OPEN 0
    Start-Sleep -Milliseconds 200
    $tops = [NativeUi]::TopLevel([uint32]$proc.Id, "DrcomNativeMainWnd", $false)
    Assert-True ($tops.Count -eq 1 -and $tops[0] -eq $ui) "open request with existing window keeps exactly one main HWND"

    # --- Close to tray destroys UI only; reopen creates a fresh window -----------
    $oldUi = $ui
    Post-Msg $ui $WM_CLOSE 0
    $deadline = (Get-Date).AddSeconds(3)
    while ([NativeUi]::IsWindow($oldUi) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 40 }
    Assert-True (![NativeUi]::IsWindow($oldUi)) "closing with tray preference destroys the main window"
    Assert-True (!$proc.HasExited) "controller process stays alive without a visible window"
    Assert-True ([NativeUi]::IsWindow($ctrl)) "hidden controller window persists while UI is destroyed"

    Post-Msg $ctrl $WM_APP_OPEN 0
    $ui2 = Wait-Window ([uint32]$proc.Id) "DrcomNativeMainWnd" $true
    Assert-True ($ui2 -ne [IntPtr]::Zero -and $ui2 -ne $oldUi) "reopen creates a new main window"
    Start-Sleep -Milliseconds 500
    $edits2 = Find-Edits $ui2
    Assert-True ($edits2.Count -eq 2) "reopened window creates fresh native EDIT controls"
    $user2 = $edits2[0]; $pass2 = $edits2[1]
    $state = Query-State $ui2 $ctrl
    Assert-True ($state -match "link=Offline;page=0;.*toggles=0101;adapter=1;eye=0;.*dpi=120;dark=0") "reopened window restores connection state, adapter, and preferences"
    Assert-True ((Get-Text $user2) -eq "abc123") "reopened window restores saved draft username"
    Assert-True (($state -match "plen=9") -and (Get-Mask $pass2) -eq $BULLET) "reopened window restores masked synthetic password (length 9)"
    Save-Shot $ui2 "12-reopened.png"

    # Keep the connecting state stable while checking its interaction with settings.
    Post-Msg $ctrl $WM_APP_PREVIEW 2
    $state = Wait-State $ui2 $ctrl 'link=Connecting;page=0' 2000
    $animated = $state -match 'timer=1'
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_OPEN_SETTINGS
    $state = Wait-State $ui2 $ctrl 'page=1;.*timer=0' 2000
    $angle = [regex]::Match($state, 'angle=(\d+)').Value
    Save-Shot $ui2 '13-connecting-settings.png'
    Start-Sleep -Milliseconds 300
    $state = Query-State $ui2 $ctrl
    Assert-True ($state -match 'link=Connecting;page=1;.*timer=0' -and $state.Contains($angle)) 'settings pauses spinner and preserves the settings frame'
    [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW $CMD_TOGGLE_SETTING 1)
    $state = Wait-State $ui2 $ctrl 'page=1;.*toggles=1101;.*timer=0' 2000
    Assert-True ($state.Contains($angle)) 'settings switch settles without ticking the connection spinner'
    [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW $CMD_TOGGLE_SETTING 0)
    [void](Send-Msg $ui2 $WM_KEYDOWN $VK_ESCAPE)
    $state = Wait-State $ui2 $ctrl 'link=Connecting;page=0' 2000
    Save-Shot $ui2 '14-return-to-connecting.png'
    if ($animated) {
        Assert-True ($state -match 'timer=1') 'returning to connecting resumes spinner'
        [void][NativeUi]::ShowWindowAsync($ui2, 6)
        [void](Wait-State $ui2 $ctrl 'timer=0' 2000)
        Assert-True ($true) 'minimizing connecting stops the animation timer'
        Post-Msg $ctrl $WM_APP_OPEN
        [void](Wait-State $ui2 $ctrl 'timer=1' 2000)
        Assert-True ($true) 'restore resumes the animation timer'
    } else {
        Write-Host 'Reduced motion: spinner timer already inactive on this host'
    }
    Post-Msg $ctrl $WM_APP_PREVIEW 0
    [void](Wait-State $ui2 $ctrl 'link=Offline' 2000)

    # Double close/reopen without a remembered password, then retry the same session.
    [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW ($CMD_TOGGLE_SETTING + 1) 0)
    [void](Send-Msg $pass2 $WM_KEYDOWN $VK_RETURN)
    [void](Wait-State $ui2 $ctrl 'link=Online' 4000)
    for ($i = 0; $i -lt 2; $i++) {
        [void](Send-Msg $ui2 $WM_CLOSE)
        Assert-True (![NativeUi]::IsWindow($ui2)) 'active main window closes to simulated tray'
        Post-Msg $ctrl $WM_APP_OPEN
        $ui2 = Wait-Window ([uint32]$proc.Id) 'DrcomNativeMainWnd'
        $state = Wait-State $ui2 $ctrl 'link=Online;.*toggles=0001;.*mask=8226;.*plen=0$' 2000
        Assert-True ($true) 'recreated window does not restore unremembered password'
    }
    Post-Msg $ctrl $WM_APP_PREVIEW 7
    [void](Wait-State $ui2 $ctrl 'link=Connecting' 2500)
    [void](Wait-State $ui2 $ctrl 'link=Online' 4000)
    Assert-True ($true) 'same synthetic session reconnects despite two empty replacement EDITs'
    [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW ($CMD_TOGGLE_SETTING + 1) 1)
    Post-Msg $ctrl $WM_APP_PREVIEW $CMD_DISCONNECT
    [void](Wait-State $ui2 $ctrl 'link=Offline' 2000)
    Post-Msg $ctrl $WM_APP_PREVIEW 7
    Start-Sleep -Milliseconds 250
    Assert-True ((Query-State $ui2 $ctrl) -match 'link=Offline') 'manual disconnect prevents a pending retry'
    $state = Query-State $ui2 $ctrl
    Assert-True ($state -match 'toggles=0101;.*mask=8226;.*plen=9$') 'newly remembered session returns to the same masked form without reopening'
    [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW 20)
    [void](Wait-State $ui2 $ctrl 'link=Online' 4000)
    Assert-True ($true) 'immediate reconnect uses the restored credential'
    [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW $CMD_DISCONNECT)
    [void](Wait-State $ui2 $ctrl 'link=Offline' 2000)

    # Confirm original prerequisite error survives all manual connect entry points.
    $pass2 = (Find-Edits $ui2)[1]
    foreach ($fault in 1..3) {
        Post-Msg $ctrl $WM_APP_PREVIEW 9 $fault
        [void](Wait-State $ui2 $ctrl 'link=Error;.*ready=0' 2000)
        [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW 20)
        [void](Send-Msg $pass2 $WM_KEYDOWN $VK_RETURN)
        Post-Msg $ctrl 0x800B
        Start-Sleep -Milliseconds 250
        Assert-True ((Query-State $ui2 $ctrl) -match 'link=Error;.*ready=0') "prerequisite fault $fault blocks action, Enter and tray Connect"
    }
    Post-Msg $ctrl $WM_APP_PREVIEW 9 0
    [void](Wait-State $ui2 $ctrl 'link=Offline;.*ready=1' 2000)

    # Exercise the real TaskbarCreated dispatch without touching Explorer.
    $taskbarCreated = [NativeUi]::RegisterWindowMessage('TaskbarCreated')
    Post-Msg $ctrl $WM_APP_PREVIEW 8 1
    Post-Msg $ui2 $WM_CLOSE
    $dialog = Wait-Window ([uint32]$proc.Id) '#32770'
    Assert-True ($dialog -ne [IntPtr]::Zero -and [NativeUi]::IsWindow($ui2)) 'unavailable tray refuses to hide the only UI'
    Post-Msg $dialog $WM_CLOSE
    Post-Msg $ctrl $WM_APP_PREVIEW 8 0
    Start-Sleep -Milliseconds 200
    [void](Send-Msg $ui2 $WM_CLOSE)
    Assert-True (![NativeUi]::IsWindow($ui2)) 'recovered tray allows closing the UI again'
    Post-Msg $ctrl $WM_APP_PREVIEW 8 1
    Post-Msg $ctrl $taskbarCreated
    Start-Sleep -Milliseconds 250
    Assert-True ([NativeUi]::TopLevel([uint32]$proc.Id, 'DrcomNativeMainWnd', $false).Count -eq 0) 'one failed TaskbarCreated attempt does not pop a window'
    $ui2 = Wait-Window ([uint32]$proc.Id) 'DrcomNativeMainWnd'
    Assert-True ($ui2 -ne [IntPtr]::Zero) 'sustained tray failure restores the manually hidden window'
    1..5 | ForEach-Object { Post-Msg $ctrl $WM_APP_OPEN }
    Start-Sleep -Milliseconds 250
    Assert-True ([NativeUi]::TopLevel([uint32]$proc.Id, 'DrcomNativeMainWnd', $false).Count -eq 1) 'repeated open requests after fallback leave exactly one window'
    $state = Query-State $ui2 $ctrl
    Assert-True ($state -match 'mask=8226;.*plen=9$') 'remember re-enabled while active survives blank inactive EDIT and tray restore'
    Save-Shot $ui2 '15-tray-recovery.png'

    # A username change must invalidate the previous account's password in the
    # native EDIT and on every submit path, even after a preference save.
    $form = Find-Edits $ui2
    [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW $CMD_TOGGLE_EYE)
    Type-Ascii $form[0] '7'
    $state = Query-State $ui2 $ctrl
    Assert-True ($state -match 'eye=0;.*mask=8226;.*ulen=7;plen=0$') 'account change clears and masks the previous password'
    [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW 20)
    [void](Wait-State $ui2 $ctrl 'link=Error' 1500)
    [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW 101 0)
    [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW 101 1)
    [void](Send-Msg $ui2 $WM_APP_UI_PREVIEW 20)
    Assert-True ((Query-State $ui2 $ctrl) -match 'link=Error;.*plen=0$') 'toggling remember cannot authorize the previous password'
    [void](Send-Msg $ctrl 0x800B)
    Assert-True ((Query-State $ui2 $ctrl) -match 'link=Error;.*plen=0$') 'tray connect also requires a new password'
    Type-Ascii $form[1] 'replacement'
    [void](Send-Msg $form[1] $WM_KEYDOWN $VK_RETURN)
    [void](Wait-State $ui2 $ctrl 'link=Online' 4000)
    Assert-True ($true) 'explicit replacement password allows the new account to connect'

    # --- Clean exit through controller closes UI and exits the process -----------
    Post-Msg $ctrl $WM_CLOSE 0
    if (!$proc.WaitForExit(4000)) { throw "controller did not exit after WM_CLOSE" }
    Assert-True ($proc.HasExited) "WM_CLOSE on controller exits process cleanly"
}
finally {
    if ($proc -and !$proc.HasExited) {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    }
}

# A cold silent autostart is different from a manually hidden window.
$silent = Start-Process -FilePath $Exe -ArgumentList '--ui-preview --preview-silent --preview-no-tray' -PassThru -WindowStyle Hidden
try {
    $ctrl = Wait-Window ([uint32]$silent.Id) 'DrcomNativeController' $false
    Assert-True ($ctrl -ne [IntPtr]::Zero) 'silent preview with unavailable tray starts the controller'
    1..4 | ForEach-Object { [void](Send-Msg $ctrl $taskbarCreated) }
    Assert-True ([NativeUi]::TopLevel([uint32]$silent.Id, 'DrcomNativeMainWnd', $false).Count -eq 0) 'silent startup never restores a window that was not manually hidden'
    Post-Msg $ctrl $WM_CLOSE
    Assert-True ($silent.WaitForExit(4000)) 'silent preview exits on controller request'
} finally {
    if (!$silent.HasExited) { Stop-Process -Id $silent.Id -Force -ErrorAction SilentlyContinue }
}
Write-Host ('SMOKE PASSED: {0} assertions' -f $passed)
