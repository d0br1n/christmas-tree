# Package the built program for Windows x86_64. Run on the windows-2025 runner after `cargo build --release` in
# desklet\, with the gvsbuild GTK it was built against unpacked in -Gtk. Writes into the repository root:
#   dist\xmas-tree-<ver>-windows-x86_64.zip          portable
#   dist\xmas-tree-<ver>-windows-x86_64-setup.exe    per-user installer
#   dist-sources\xmas-tree-<ver>-sources-windows.tar the sources of the bundled libraries (publish on the same release)
param(
    [string]$Gtk = 'C:\gtk',
    [string]$Exe = '',
    [string]$Redist = ''  # the Visual C++ runtime's directory; found through Visual Studio when empty
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$env:PYTHONUTF8 = '1'  # licence texts are not all in the Windows code page
$root = (Resolve-Path (Join-Path $PSScriptRoot '..' '..')).Path
if (-not $Exe) { $Exe = Join-Path $root 'desklet' 'target' 'release' 'xmas-tree.exe' }
$Exe = (Resolve-Path $Exe).Path
# the icon is linked in by desklet/app/build.rs: a program without one shows the blank default everywhere
Add-Type -Namespace Xmas -Name Shell -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("shell32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern uint ExtractIconExW(string file, int index, System.IntPtr[] large, System.IntPtr[] small, uint count);
'@
if ([Xmas.Shell]::ExtractIconExW($Exe, -1, $null, $null, 0) -lt 1) { throw "package: $Exe has no icon resource" }

function Invoke-Native([string]$what, [scriptblock]$command) {
    & $command
    if ($LASTEXITCODE -ne 0) { throw "package: $what failed ($LASTEXITCODE)" }
}

$match = Select-String -Path (Join-Path $root 'desklet' 'app' 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1
if (-not $match) { throw 'package: no version in desklet\app\Cargo.toml' }
$version = $match.Matches[0].Groups[1].Value

if (-not $Redist) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio' 'Installer' 'vswhere.exe'
    $vs = & $vswhere -latest -products * -property installationPath
    if (-not $vs) { throw 'package: no Visual Studio found' }
    $Redist = Get-ChildItem (Join-Path $vs 'VC' 'Redist' 'MSVC') -Directory |
        Where-Object { $_.Name -match '^\d+\.\d+\.\d+$' } | Sort-Object { [version]$_.Name } -Descending |
        ForEach-Object { Get-ChildItem (Join-Path $_.FullName 'x64') -Directory -Filter 'Microsoft.VC*.CRT' -ErrorAction SilentlyContinue } |
        Select-Object -First 1 -ExpandProperty FullName
    if (-not $Redist) { throw "package: no Visual C++ runtime under $vs" }
}
"Visual C++ runtime: $Redist"

$name = "xmas-tree-$version-windows-x86_64"
$build = Join-Path $root 'build' 'windows'
$stage = Join-Path $build $name
$dist = Join-Path $root 'dist'
$distSources = Join-Path $root 'dist-sources'
New-Item -ItemType Directory -Force $build, $dist, $distSources | Out-Null
$bundle = Join-Path $PSScriptRoot 'bundle.py'

Invoke-Native 'staging' { python $bundle stage --gtk $Gtk --redist $Redist --exe $Exe --out $stage }
Invoke-Native 'notices' {
    python (Join-Path $root 'packaging' 'notices.py') (Join-Path $stage 'licenses') x86_64-pc-windows-msvc
}
Copy-Item (Join-Path $root 'packaging' 'icons' 'xmas-tree.ico') $stage
$lib = Get-Content (Join-Path $stage 'licenses' 'gtk-runtime' 'manifest.json') -Raw | ConvertFrom-Json
@"
GTK and the other libraries next to xmas-tree.exe are separate programs under their own licences (mostly the GNU LGPL),
whose texts are in gtk-runtime\. You may replace any of those DLLs with your own build of the library.

They are the unmodified binaries of gvsbuild $($lib.gvsbuild). The exact corresponding source (upstream archives, build
recipes and patches) is the file xmas-tree-$version-sources-windows.tar, published on the same release page as this
download: https://github.com/d0br1n/christmas-tree/releases

The symbolic icons are from the GNOME project's Adwaita icon theme (LGPL v3 or CC BY-SA 3.0), rendered to PNG.

The vcruntime*.dll files are Microsoft's Visual C++ runtime, redistributed under the Visual Studio licence terms.

This software is based in part on the work of the Independent JPEG Group. Portions of this software are copyright
(c) The FreeType Project (www.freetype.org). All rights reserved.
"@ | Set-Content (Join-Path $stage 'licenses' 'SOURCES.txt') -Encoding utf8

$zip = Join-Path $dist "$name.zip"
Remove-Item $zip -ErrorAction SilentlyContinue
Add-Type -AssemblyName System.IO.Compression.FileSystem
# the last argument keeps the folder itself as the zip's single top entry
[IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, [IO.Compression.CompressionLevel]::Optimal, $true)

# Inno Setup 6 is preinstalled on windows-2025 (actions/runner-images)
$iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6' 'ISCC.exe'
if (-not (Test-Path $iscc)) { $iscc = (Get-Command iscc.exe -ErrorAction Stop).Source }
"Inno Setup: $((Get-Item $iscc).VersionInfo.ProductVersion) $iscc"
Invoke-Native 'the installer' {
    & $iscc /Qp "/DVersion=$version" "/DStageDir=$stage" "/DOutputDir=$dist" "/DOutputName=$name-setup" `
    (Join-Path $PSScriptRoot 'installer.iss')
}

Invoke-Native 'the source archive' {
    python $bundle sources --manifest (Join-Path $stage 'licenses' 'gtk-runtime' 'manifest.json') `
        --out (Join-Path $distSources "xmas-tree-$version-sources-windows.tar") --cache (Join-Path $build 'sources')
}

$unpacked = (Get-ChildItem $stage -Recurse -File | Measure-Object Length -Sum).Sum
"unpacked: {0:N1} MB" -f ($unpacked / 1MB)
Get-ChildItem $dist, $distSources -File | ForEach-Object { "{0}: {1:N1} MB" -f $_.Name, ($_.Length / 1MB) }
