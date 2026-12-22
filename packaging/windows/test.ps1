# Test the Windows downloads (not the build tree) on a machine with NO GTK: the portable zip, then the installer
# (install with "start at login", run, upgrade over the running copy, uninstall while it runs). Needs the artifacts in
# -Dist, this directory's bundle.py and Python. FOR CI ONLY: it installs and uninstalls in the current user's profile,
# writes %APPDATA%\xmas-tree and the HKCU Run key, and ends the copies it started.
param(
    [string]$Dist = 'dist',
    [string]$Shots = 'shots'
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
if (-not $env:CI) { throw 'test: refusing to run outside CI (set CI=1 on a throwaway machine)' }
$Dist = (Resolve-Path $Dist).Path
New-Item -ItemType Directory -Force $Shots | Out-Null
$Shots = (Resolve-Path $Shots).Path
$python = (Get-Command python -ErrorAction Stop).Source
$bundle = Join-Path $PSScriptRoot 'bundle.py'

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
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
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    // the process's visible windows of at least 400x400: the widget, and the decorator when it is open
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
}
'@

function Fail($why) { throw "test: FAIL: $why" }

function Wait-For([string]$what, [int]$seconds, [scriptblock]$done) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while (-not (& $done)) {
        if ((Get-Date) -gt $deadline) { Fail "timed out waiting for $what" }
        Start-Sleep -Milliseconds 250
    }
}

if (Test-Path 'C:\gtk') { Fail 'C:\gtk exists: this machine can hide a missing DLL' }
$system = Join-Path $env:SystemRoot 'System32'
$env:PATH = "$system;$env:SystemRoot;$(Join-Path $system 'Wbem')"
foreach ($v in 'XDG_CONFIG_HOME', 'XDG_DATA_DIRS', 'XDG_DATA_HOME', 'GSETTINGS_SCHEMA_DIR', 'GTK_DATA_PREFIX',
    'GDK_PIXBUF_MODULE_FILE', 'GTK_PATH', 'GTK_EXE_PREFIX') {
    Remove-Item "env:$v" -ErrorAction SilentlyContinue
}
$env:XMAS_TREE_TRACE = '1'
$env:XMAS_INSTANCE = 'ci'
$work = Join-Path ([IO.Path]::GetTempPath()) "xmas test $PID"  # a space in the path, on purpose
New-Item -ItemType Directory $work | Out-Null
$started = [System.Collections.Generic.List[System.Diagnostics.Process]]::new()

function Start-App([string]$exe, [string]$tag) {
    $p = Start-Process $exe -PassThru -RedirectStandardError (Join-Path $work "$tag.err") `
        -RedirectStandardOutput (Join-Path $work "$tag.out")
    $null = $p.Handle  # keeps the exit code readable
    $started.Add($p)
    $p
}

# the only line allowed: GTK tries an SVG check mark, has no SVG loader, and draws the PNG one that comes with it
function Test-Stderr([string]$tag) {
    $file = Join-Path $work "$tag.err"
    $lines = @(Get-Content $file -ErrorAction SilentlyContinue)
    "--- $tag stderr"; $lines
    $bad = $lines | Where-Object {
        $_ -match 'WARNING|CRITICAL|ERROR|[Ll]oader|[Ii]con|[Cc]ould not|[Cc]annot|[Ff]ailed|schema' -and
        $_ -notmatch 'check-symbolic\.svg|pixbuf loaders or the mime database could not be found|^trace:'
    }
    if ($bad) { Fail "warnings on stderr ($tag): $($bad -join ' | ')" }
}

# Every module the program has loaded from outside Windows must be its own: the Visual C++ runtime is installed on the
# runner, so a copy missing from the bundle would otherwise go unnoticed.
function Test-Modules($process, [string]$dir) {
    $process.Refresh()
    $windows = $env:SystemRoot.ToLower() + '\'
    $own = $dir.ToLower() + '\'
    $foreign = $process.Modules | ForEach-Object FileName |
        Where-Object { -not $_.ToLower().StartsWith($own) -and -not $_.ToLower().StartsWith($windows) }
    if ($foreign) { Fail "loaded from outside the bundle: $($foreign -join ', ')" }
    $runtime = $process.Modules | Where-Object ModuleName -like 'vcruntime*'
    foreach ($m in $runtime) {
        if (-not $m.FileName.ToLower().StartsWith($own)) { Fail "$($m.FileName) is not the bundled runtime" }
    }
    "modules: $(@($process.Modules).Count) loaded, all from the bundle or Windows"
}

function Save-Screenshot([string]$name) {
    $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $image = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($image)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $image.Save((Join-Path $Shots "$name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $image.Dispose()
}

# Run a copy: first draw, a second launch opens the decorator in it, screenshot, close the decorator (which saves).
# The widget is left running and returned.
function Test-Run([string]$exe, [string]$name, [string]$saveFile) {
    $dir = Split-Path $exe
    $pe = [IO.File]::ReadAllBytes($exe)
    if ([BitConverter]::ToUInt16($pe, [BitConverter]::ToInt32($pe, 0x3c) + 0x5c) -ne 2) { Fail 'a console program' }
    $widget = Start-App $exe $name
    Wait-For "the first draw ($name)" 60 {
        if ($widget.HasExited) {
            Get-Content (Join-Path $work "$name.err") | Out-Host
            Fail "the widget exited with $($widget.ExitCode)"
        }
        Select-String -Path (Join-Path $work "$name.err") -Pattern 'trace: first draw' -Quiet
    }
    Start-Sleep 2
    Test-Modules $widget $dir | Out-Host
    $hwnd = @([Win]::Large($widget.Id))
    if ($hwnd.Count -ne 1) { Fail "expected one window, found $($hwnd.Count)" }

    $second = Start-App $exe "$name-second"
    if (-not $second.WaitForExit(15000)) { Fail 'the second launch did not exit' }
    Wait-For 'the decorator' 30 { @([Win]::Large($widget.Id)).Count -eq 2 }
    Start-Sleep 3
    $decorator = @([Win]::Large($widget.Id)) | Where-Object { -not ([Win]::GetWindowLong($_, -20) -band 0x80) }
    if (-not $decorator) { Fail 'no decorator window' }
    # above whatever the runner has open, for the picture: HWND_TOPMOST, no move, no size
    [void][Win]::SetWindowPos($decorator[0], [IntPtr]-1, 0, 0, 0, 0, 0x3)
    Start-Sleep 1
    Save-Screenshot $name
    [void][Win]::PostMessage($decorator[0], 0x10, [IntPtr]::Zero, [IntPtr]::Zero)  # WM_CLOSE
    Wait-For 'the decorator to close' 15 { @([Win]::Large($widget.Id)).Count -eq 1 }
    Wait-For "the save file $saveFile" 15 { Test-Path $saveFile }
    if ($widget.HasExited) { Fail 'the widget exited with its decorator' }
    Test-Stderr $name | Out-Host
    Test-Stderr "$name-second" | Out-Host
    $widget
}

function Test-Bundle([string]$dir) {
    & $python $bundle check $dir
    if ($LASTEXITCODE -ne 0) { Fail "import check of $dir" }
    foreach ($f in 'xmas-tree.exe', 'share\glib-2.0\schemas\gschemas.compiled', 'share\icons\Adwaita\index.theme',
        'share\icons\Adwaita\16x16\ui\pan-down-symbolic.symbolic.png',
        'share\icons\Adwaita\16x16\actions\list-add-symbolic.symbolic.png',
        'licenses\LICENSE.txt', 'licenses\SOURCES.txt', 'licenses\rust-crates.txt', 'licenses\gtk-runtime\gtk3\COPYING') {
        if (-not (Test-Path (Join-Path $dir $f))) { Fail "$f is missing from $dir" }
    }
}

function Get-One([string]$pattern) {
    $found = @(Get-ChildItem $Dist -Filter $pattern -File)
    if ($found.Count -ne 1) { Fail "expected one $pattern in $Dist, found $($found.Count)" }
    $found[0].FullName
}

$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$approved = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{6F1B0E57-9D0C-4C7A-9B8E-3A4D2C51E7F2}_is1'
function Get-Value([string]$key) { (Get-ItemProperty $key -ErrorAction SilentlyContinue).'xmas-tree' }

try {
    # ---- the portable zip
    Expand-Archive (Get-One 'xmas-tree-*-windows-x86_64.zip') $work
    $portable = @(Get-ChildItem $work -Directory -Filter 'xmas-tree-*')[0].FullName
    Test-Bundle $portable
    $env:XDG_CONFIG_HOME = Join-Path $work 'config'
    $widget = Test-Run (Join-Path $portable 'xmas-tree.exe') 'windows-zip' (Join-Path $env:XDG_CONFIG_HOME 'xmas-tree' 'tree.json')
    $widget.Kill(); $widget.WaitForExit()
    Remove-Item env:XDG_CONFIG_HOME
    'portable zip: ok'

    # ---- the installer, with the save file where users have it
    $setup = Get-One 'xmas-tree-*-windows-x86_64-setup.exe'
    $save = Join-Path $env:APPDATA 'xmas-tree' 'tree.json'
    # "disabled" in Task Manager: the install task must clear it
    New-Item -Force $approved -ErrorAction SilentlyContinue | Out-Null
    Set-ItemProperty $approved 'xmas-tree' ([byte[]](3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)) -Type Binary
    function Install([string]$tag) {
        $log = Join-Path $work "$tag.log"
        $p = Start-Process $setup -PassThru -Wait -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART',
        '/CURRENTUSER', '/TASKS=startup', "/LOG=`"$log`""
        if ($p.ExitCode -ne 0) { Get-Content $log | Out-Host; Fail "the installer exited with $($p.ExitCode)" }
    }
    Install 'install'
    $app = (Get-ItemProperty $uninstallKey).InstallLocation.TrimEnd('\')
    "installed in $app"
    if (-not $app.ToLower().StartsWith($env:LOCALAPPDATA.ToLower())) { Fail 'not a per-user install directory' }
    Test-Bundle $app
    $exe = Join-Path $app 'xmas-tree.exe'
    $shortcut = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Xmas Tree.lnk'
    if (-not (Test-Path $shortcut)) { Fail 'no Start menu entry' }
    if ((Get-Value $run) -ne "`"$exe`"") { Fail "Run value is '$(Get-Value $run)'" }
    if (Get-Value $approved) { Fail 'the Task Manager mark was not cleared' }

    $widget = Test-Run $exe 'windows-installed' $save

    # an upgrade over the running copy
    Install 'upgrade'
    if (-not $widget.WaitForExit(30000)) { Fail 'the upgrade left the old copy running' }
    Test-Bundle $app
    $widget = Test-Run $exe 'windows-upgraded' $save

    # uninstall while it runs; the uninstaller hands over to a copy of itself and returns early
    $uninstall = (Get-ItemProperty $uninstallKey).UninstallString.Trim('"')
    Start-Process $uninstall -Wait -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
    Wait-For 'the app to stop' 60 { $widget.HasExited }
    Wait-For 'the files to go' 120 { -not (Test-Path $app) }
    Wait-For 'the uninstall entry to go' 60 { -not (Test-Path $uninstallKey) }
    if (Test-Path $shortcut) { Fail 'the Start menu entry is still there' }
    if (Get-Value $run) { Fail 'the Run value is still there' }
    if (-not (Test-Path $save)) { Fail 'the save file was removed' }
    'installer: ok'
    'test: ok'
} finally {
    foreach ($p in $started) { if (-not $p.HasExited) { $p.Kill() } }
    Get-ChildItem $work -Filter '*.log' -ErrorAction SilentlyContinue | ForEach-Object {
        Copy-Item $_.FullName (Join-Path $Shots "windows-$($_.Name)")
    }
}
