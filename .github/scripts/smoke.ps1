# Smoke check (Windows): the built widget has no console, starts, draws its first frame, stays up as a tool window
# that goes back to the bottom when another program raises it, and a second launch opens the decorator in it and leaves.
# The save file goes to a scratch directory, but FOR CI ONLY: it moves the mouse, presses keys, minimises windows that
# cover the widget, and switches "Start at login" on and off in the real HKCU Run key.
param([Parameter(Mandatory)][string]$Bin)
$ErrorActionPreference = 'Stop'
$Bin = (Resolve-Path $Bin).Path

# the .exe carries an icon of its own (without one, GTK gives its windows its cube)
Add-Type -Namespace Smoke -Name Shell -MemberDefinition '[DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    public static extern uint ExtractIconEx(string file, int index, IntPtr large, IntPtr small, uint count);'
$icons = [Smoke.Shell]::ExtractIconEx($Bin, -1, [IntPtr]::Zero, [IntPtr]::Zero, 0)
"icons in the .exe: $icons"
if ($icons -lt 1) { throw 'smoke: FAIL: the .exe has no icon' }

Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class Win {
    delegate bool EnumProc(IntPtr h, IntPtr p);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr p);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr h, int index);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int x, int y, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    public static void Click(int x, int y, bool right) {
        SetCursorPos(x, y);
        mouse_event(right ? 0x8u : 0x2u, 0, 0, 0, UIntPtr.Zero);
        mouse_event(right ? 0x10u : 0x4u, 0, 0, 0, UIntPtr.Zero);
    }
    public static void Key(byte vk) {
        keybd_event(vk, 0, 0, UIntPtr.Zero);
        keybd_event(vk, 0, 2, UIntPtr.Zero);
    }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(POINT p);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint flags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int how);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, System.Text.StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);
    // the top-level window a click at (x, y) would reach
    public static IntPtr At(int x, int y) { return GetAncestor(WindowFromPoint(new POINT { X = x, Y = y }), 2); }
    public static string Describe(IntPtr h) {
        var c = new System.Text.StringBuilder(128); var t = new System.Text.StringBuilder(128);
        GetClassName(h, c, 128); GetWindowText(h, t, 128);
        return c + " '" + t + "'";
    }
    public static int Visible(uint pid) {
        int n = 0;
        EnumWindows((h, p) => {
            uint owner; GetWindowThreadProcessId(h, out owner);
            RECT r; GetWindowRect(h, out r);
            if (owner == pid && IsWindowVisible(h) && r.Right - r.Left > 40 && r.Bottom - r.Top > 40) n++;
            return true;
        }, IntPtr.Zero);
        return n;
    }
    public static IntPtr[] Large(uint pid) {
        var found = new List<IntPtr>();
        EnumWindows((h, p) => {
            uint owner; GetWindowThreadProcessId(h, out owner);
            RECT r; GetWindowRect(h, out r);
            if (owner == pid && IsWindowVisible(h) && r.Right - r.Left >= 400 && r.Bottom - r.Top >= 400) found.Add(h);
            return true;
        }, IntPtr.Zero);
        return found.ToArray();
    }
    // is `below` under `above` in the z-order?
    public static bool IsBelow(IntPtr below, IntPtr above) {
        for (var h = GetWindow(above, 2); h != IntPtr.Zero; h = GetWindow(h, 2))
            if (h == below) return true;
        return false;
    }
}
'@

function Fail($why) { throw "smoke: FAIL: $why" }

# the PE header's subsystem: 2 is a GUI program (no console window), 3 a console one
$pe = [IO.File]::ReadAllBytes($Bin)
$subsystem = [BitConverter]::ToUInt16($pe, [BitConverter]::ToInt32($pe, 0x3c) + 0x5c)
if ($subsystem -ne 2) { Fail "subsystem $subsystem, so a console window would open" }

$tmp = Join-Path ([IO.Path]::GetTempPath()) "xmas-smoke-$PID"
New-Item -ItemType Directory $tmp | Out-Null
$env:XDG_CONFIG_HOME = $tmp
$env:XMAS_INSTANCE = 'ci'
$env:XMAS_TREE_TRACE = '1'
$widget = $null
$other = $null
try {
    $widget = Start-Process $Bin -PassThru -RedirectStandardError "$tmp\err" -RedirectStandardOutput "$tmp\out"
    Start-Sleep 8
    if ($widget.HasExited) { Fail "the widget exited with $($widget.ExitCode)" }
    $trace = Select-String -Path "$tmp\err" -Pattern 'trace: first draw'
    if (-not $trace) { Fail 'no first draw' }
    $trace.Line
    $widget.Refresh()
    "memory: working set {0} kB, private {1} kB" -f ($widget.WorkingSet64 / 1KB), ($widget.PrivateMemorySize64 / 1KB)
    "cpu time after 8 s: {0:N2} s" -f $widget.TotalProcessorTime.TotalSeconds

    $windows = @([Win]::Large($widget.Id))
    if ($windows.Count -ne 1) { Fail "expected one window, found $($windows.Count)" }
    $hwnd = $windows[0]
    $rect = New-Object Win+RECT
    [void][Win]::GetWindowRect($hwnd, [ref]$rect)
    $ex = [Win]::GetWindowLong($hwnd, -20)
    "widget window: {0}x{1} at {2},{3}, extended style 0x{4:x8}" -f ($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top), $rect.Left, $rect.Top, $ex
    if (-not ($ex -band 0x80)) { Fail 'not a tool window (it would show in the taskbar and Alt-Tab)' }

    # the right-click menu: it closes on a click elsewhere, and "Start at login" writes the Run key and takes it back
    $run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    function RunValue { (Get-ItemProperty $run -ErrorAction SilentlyContinue).'xmas-tree' }
    # the widget is at the bottom: minimise whatever the runner has lying over the point we click
    for ($i = 0; $i -lt 10; $i++) {
        $at = [Win]::At($rect.Left + 60, $rect.Top + 120)
        if ($at -eq $hwnd) { break }
        "covering the widget, minimised: $([Win]::Describe($at))"
        [void][Win]::ShowWindow($at, 6)
        Start-Sleep 1
    }
    if ([Win]::At($rect.Left + 60, $rect.Top + 120) -ne $hwnd) { Fail 'the widget cannot be reached by a click' }
    function OpenMenu {
        [Win]::Click($rect.Left + 60, $rect.Top + 120, $true)
        Start-Sleep 1
        if ([Win]::Visible($widget.Id) -ne 2) { Fail "no menu after a right click ($([Win]::Visible($widget.Id)) windows)" }
    }
    function ToggleLogin {
        OpenMenu
        foreach ($i in 1..4) { [Win]::Key(0x28) }  # Down
        [Win]::Key(0x0D)                           # Enter
        Start-Sleep 1
    }
    OpenMenu
    [Win]::Click([Math]::Max(0, $rect.Left - 100), $rect.Top + 400, $false)
    Start-Sleep 1
    if ([Win]::Visible($widget.Id) -ne 1) { Fail 'the menu stayed open after a click elsewhere' }
    'menu: opens, and closes on a click elsewhere'
    if (RunValue) { Fail 'start at login is on without being chosen' }
    ToggleLogin
    if ((RunValue) -ne "`"$Bin`"") { Fail "Run value is '$(RunValue)'" }
    "start at login: $(RunValue)"
    ToggleLogin
    if (RunValue) { Fail 'the menu did not remove the Run value' }
    'start at login: off again'

    # another program raises the widget: it must go back under an ordinary window
    $other = Start-Process notepad -PassThru
    for ($i = 0; $i -lt 50 -and -not ($other.MainWindowHandle -ne 0); $i++) { Start-Sleep -Milliseconds 200; $other.Refresh() }
    if ($other.MainWindowHandle -eq 0) {
        'z-order: NOT CHECKED (no window from notepad on this runner)'
    } else {
        # HWND_TOP, no move, no size, no activate
        [void][Win]::SetWindowPos($hwnd, [IntPtr]::Zero, 0, 0, 0, 0, 0x13)
        Start-Sleep 1
        if (-not [Win]::IsBelow($hwnd, $other.MainWindowHandle)) { Fail 'the widget came above an ordinary window' }
        'z-order: still below an ordinary window after SetWindowPos(HWND_TOP)'
    }

    # a menu opened on the tree next to another window that lies over it must be drawn over that window
    # notepad is done with, and may lie where the next window goes
    if (-not $other.HasExited) { $other.Kill(); [void]$other.WaitForExit(5000) }
    Start-Sleep 1
    Add-Type -AssemblyName System.Windows.Forms
    $over = New-Object Windows.Forms.Form
    $over.StartPosition = 'Manual'
    $over.Location = New-Object Drawing.Point (($rect.Left + 90), ($rect.Top + 100))
    $over.Size = New-Object Drawing.Size 300, 300
    "foreground before the test window: $([Win]::Describe([Win]::GetForegroundWindow()))"
    $over.Show()
    # in and out of the topmost band: HWND_TOP does not lift a background process's window over the foreground one
    [void][Win]::SetWindowPos($over.Handle, [IntPtr](-1), 0, 0, 0, 0, 0x13)
    [void][Win]::SetWindowPos($over.Handle, [IntPtr](-2), 0, 0, 0, 0, 0x13)
    [Windows.Forms.Application]::DoEvents()
    Start-Sleep 1
    $px = $rect.Left + 110
    $py = $rect.Top + 135
    if ([Win]::At($px, $py) -ne $over.Handle) { Fail "the test window is not over the widget: $([Win]::Describe([Win]::At($px, $py)))" }
    OpenMenu
    [Windows.Forms.Application]::DoEvents()
    $top = [Win]::At($px, $py)
    "menu over another window: $([Win]::Describe($top))"
    if ($top -eq $over.Handle -or $top -eq $hwnd) { Fail 'the menu is hidden behind the other window' }
    [Win]::Key(0x1B)   # Esc
    Start-Sleep 1
    [Windows.Forms.Application]::DoEvents()
    if ([Win]::At($px, $py) -ne $over.Handle) { Fail 'the widget came above the other window with its menu' }
    $over.Close()

    # the widget takes the foreground for its menu, and must not keep it
    function Pump { foreach ($i in 1..10) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 100 } }
    function Front { [Win]::Describe([Win]::GetForegroundWindow()) }
    function NewForm($x, $title) {
        $f = New-Object Windows.Forms.Form
        $f.Text = $title
        $f.StartPosition = 'Manual'
        $f.Location = New-Object Drawing.Point $x, ($rect.Top + 300)
        $f.Size = New-Object Drawing.Size 200, 200
        $f.Show()
        [void][Win]::SetWindowPos($f.Handle, [IntPtr](-1), 0, 0, 0, 0, 0x13)
        [void][Win]::SetWindowPos($f.Handle, [IntPtr](-2), 0, 0, 0, 0, 0x13)
        Pump
        $f
    }
    # a real click into it, as a user's
    function Activate($f) {
        [Win]::Click($f.Left + 100, $f.Top + 100, $false)
        Pump
        if ([Win]::GetForegroundWindow() -ne $f.Handle) { Fail "the test window $($f.Text) is not in front: $(Front)" }
    }
    function Expect($f, $case) {
        Pump
        if ([Win]::Visible($widget.Id) -ne 1) { Fail "${case}: the menu is still open" }
        if ([Win]::GetForegroundWindow() -ne $f.Handle) { Fail "${case}: the foreground is $(Front), not $($f.Text)" }
        "foreground after ${case}: $(Front)"
    }
    $a = NewForm ($rect.Left + 250) 'window A'
    $b = NewForm ($rect.Left + 480) 'window B'

    Activate $a; OpenMenu; [Win]::Key(0x1B); Expect $a 'Esc'
    Activate $a; OpenMenu; [Win]::Click($b.Left + 100, $b.Top + 100, $false); Expect $b 'a click on another window'
    Activate $a; OpenMenu; [Win]::Click($rect.Left + 60, $rect.Top + 500, $false); Expect $a 'a click on the tree'

    # Decorate...: the decorator comes to the front and stays there
    Activate $a; OpenMenu
    [Win]::Key(0x28); [Win]::Key(0x0D)
    Pump; Start-Sleep 3; Pump
    $front = [Win]::GetForegroundWindow()
    if ([Win]::Describe($front) -notmatch 'decorate') { Fail "Decorate...: the foreground is $(Front), not the decorator" }
    "foreground after Decorate...: $(Front)"
    [void][Win]::PostMessage($front, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)   # WM_CLOSE
    Pump
    if (@([Win]::Large($widget.Id)).Count -ne 1) { Fail 'the decorator did not close' }

    # the window that was in front is gone by the time the menu closes
    Activate $a; OpenMenu; $a.Close(); [Win]::Key(0x1B); Pump
    if ([Win]::GetForegroundWindow() -eq $hwnd) { Fail 'the widget kept the foreground after the window before it closed' }
    "foreground with the earlier window gone: $(Front)"
    $b.Close()

    $second = Start-Process $Bin -PassThru -RedirectStandardError "$tmp\err2" -RedirectStandardOutput "$tmp\out2"
    if (-not $second.WaitForExit(10000)) { $second.Kill(); Fail 'the second launch did not exit' }
    Start-Sleep 4
    if ($widget.HasExited) { Fail "the widget exited after a second launch" }
    $count = @([Win]::Large($widget.Id)).Count
    "windows after a second launch: $count"
    if ($count -ne 2) { Fail 'the second launch did not open the decorator' }
    if (Get-Process gdbus -ErrorAction SilentlyContinue) { Fail 'a D-Bus daemon (gdbus.exe) was started' }
    'no gdbus.exe running'
    'smoke: ok'
} finally {
    foreach ($p in $widget, $other) { if ($p -and -not $p.HasExited) { $p.Kill() } }
    '--- stderr'
    Get-Content "$tmp\err", "$tmp\err2" -ErrorAction SilentlyContinue
}
