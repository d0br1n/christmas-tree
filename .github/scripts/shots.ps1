# Screenshots of the decorator's panel on Windows, for a look at the font, drawers, sliders and pictures there.
# FOR CI ONLY: it moves the mouse and minimises other windows. A shot that cannot be taken is a warning, not a failure.
param([Parameter(Mandatory)][string]$Bin, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
$Bin = (Resolve-Path $Bin).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Shot {
    delegate bool EnumProc(IntPtr h, IntPtr p);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr p);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref System.Drawing.Point p);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int x, int y, uint data, UIntPtr extra);
    public static IntPtr Decorator(uint pid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, p) => {
            uint owner; GetWindowThreadProcessId(h, out owner);
            var t = new System.Text.StringBuilder(128); GetWindowText(h, t, 128);
            if (owner == pid && IsWindowVisible(h) && t.ToString().Contains("decorate")) found = h;
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
'@ -ReferencedAssemblies System.Drawing, System.Drawing.Primitives

$tmp = Join-Path ([IO.Path]::GetTempPath()) "xmas-shots-$PID"
New-Item -ItemType Directory $tmp | Out-Null
$env:XDG_CONFIG_HOME = $tmp
$env:XMAS_INSTANCE = 'shots'
$widget = $null
try {
    [void][Shot]::SetProcessDPIAware()
    $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    "screen: $($screen.Width)x$($screen.Height)"
    $widget = Start-Process $Bin -PassThru -RedirectStandardError "$tmp\err" -RedirectStandardOutput "$tmp\out"
    Start-Sleep 5
    (Start-Process $Bin -PassThru -RedirectStandardError "$tmp\err2" -RedirectStandardOutput "$tmp\out2").WaitForExit(10000) | Out-Null
    Start-Sleep 4
    $hwnd = [Shot]::Decorator($widget.Id)
    if ($hwnd -eq [IntPtr]::Zero) { throw 'no decorator window' }
    [void][Shot]::SetForegroundWindow($hwnd)
    Start-Sleep 1
    $rect = New-Object Shot+RECT
    [void][Shot]::GetClientRect($hwnd, [ref]$rect)
    $origin = New-Object System.Drawing.Point 0, 0
    [void][Shot]::ClientToScreen($hwnd, [ref]$origin)
    "decorator: $($rect.Right)x$($rect.Bottom) at $($origin.X),$($origin.Y)"
    # GTK draws the title bar and the shadow itself on Windows, inside this rectangle
    $right = $origin.X + $rect.Right - 26
    $top = $origin.Y + 60
    $height = $rect.Bottom - 60 - 29
    # positions on the panel are counted from the content's right edge (the panel is 360 wide) and its top
    function At($x, $y) { [void][Shot]::SetCursorPos($right - 360 + $x, $top + $y); Start-Sleep -Milliseconds 150 }
    function Down { [Shot]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero) }
    function Up { [Shot]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero) }
    function Click($x, $y) { At $x $y; Down; Start-Sleep -Milliseconds 80; Up; Start-Sleep -Milliseconds 900 }
    function Shoot($name) {
        try {
            $bmp = New-Object Drawing.Bitmap $screen.Width, $screen.Height
            $g = [Drawing.Graphics]::FromImage($bmp)
            $g.CopyFromScreen(0, 0, 0, 0, $bmp.Size)
            $bmp.Save("$Out\$name.png")
            "shot: $name"
        } catch { "::warning::no screenshot ${name}: $_" }
    }
    # the same steps as in shots.swift
    Shoot '1-ornaments'
    Click 145 340                      # hang a star: it is selected, and the tag shows
    Shoot '2-tag'
    Click -500 60                      # the sky: let go of it
    Click 174 104                      # push the drawer in: the fronts are 51 apart now
    Shoot '3-closed'
    Click 174 155; Shoot '4-strings'; Click 174 155
    Click 174 206
    At 200 502; Down; At 215 502; At 230 502; Shoot '5-lights-slider-held'; Up; Start-Sleep 1
    Click 174 206
    Click 174 257; Shoot '6-tree'; Click 174 257
    Click 174 308; Shoot '7-sky'
    Click 278 ($height - 32); Start-Sleep 1; Shoot '8-taken-down'
    if ($widget.HasExited) { throw "the widget exited with $($widget.ExitCode)" }
} finally {
    if ($widget -and -not $widget.HasExited) { $widget.Kill() }
    '--- stderr'
    Get-Content "$tmp\err", "$tmp\err2" -ErrorAction SilentlyContinue
}
