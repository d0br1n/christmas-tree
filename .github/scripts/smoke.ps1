# Smoke check (Windows): the built widget has no console, starts, draws its first frame, stays up as a tool window
# that goes back to the bottom when another program raises it, and a second launch opens the decorator in it and leaves.
# Uses a scratch config directory.
param([Parameter(Mandatory)][string]$Bin)
$ErrorActionPreference = 'Stop'
$Bin = (Resolve-Path $Bin).Path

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
