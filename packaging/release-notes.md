# Christmas tree @VERSION@

A small animated Christmas tree that sits on your desktop.

**Nobody has used these builds on a real Windows PC or Mac yet, so Windows and macOS are experimental.** The automatic
tests install each download on a clean machine, start it and open the decorator; they cannot tell how it behaves on a
desktop. On Linux only Cinnamon has been used by a person; other desktops are untested.

The Intel Mac build is untested on a real Mac: no one on the project has one.

## Which file

| System | File |
|---|---|
| Windows 10/11, installer (no administrator rights) | `xmas-tree-@VERSION@-windows-x86_64-setup.exe` |
| Windows, portable | `xmas-tree-@VERSION@-windows-x86_64.zip` |
| Mac with Apple silicon | `xmas-tree-@VERSION@-macos-arm64.dmg` |
| Mac with an Intel processor | `xmas-tree-@VERSION@-macos-x86_64.dmg` |
| Debian, Ubuntu, Mint | `xmas-tree_@VERSION@_amd64.deb` |
| Fedora | `xmas-tree-@VERSION@-1.x86_64.rpm` |
| Any Linux | `xmas-tree-@VERSION@-x86_64.AppImage`, or `xmas-tree-@VERSION@-linux-x86_64.tar.gz` (uses your GTK 3) |

Needs: macOS 11 or later (Apple silicon or Intel); on Linux, glibc 2.35 or newer (Ubuntu 22.04,
Debian 12, Fedora 36 or newer).

The right-click menu has **Start at login**. It is off until you choose it.

## First start on Windows

The files are not signed, so Windows shows **"Windows protected your PC"**. Choose **More info**, then **Run anyway**
([Microsoft on SmartScreen](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)).
If **Smart App Control** is on (some Windows 11 PCs), it blocks unsigned programs that have no reputation yet, and
this program has none.

## First start on macOS

The app is not notarised by Apple, so the first start is refused. Drag **Xmas Tree** into **Applications**, open it from
there, then close the warning. Open **System Settings > Privacy & Security**, scroll down, click **Open Anyway**, and
confirm, with your password if asked ([Apple: open apps safely](https://support.apple.com/en-us/102445)). The button is there for about an hour
after the refused start.

## Checking a download

`SHA256SUMS` lists every file: `sha256sum -c --ignore-missing SHA256SUMS`.

## Licences

xmas-tree is MIT licensed. The Windows, macOS and AppImage downloads also contain GTK and the libraries it needs, many
of them under the GNU LGPL; each download carries their licence texts. The exact corresponding source code, with the
build recipes and patches, is attached to this release as the `xmas-tree-@VERSION@-sources-*.tar` files. You may replace
any of the bundled libraries with your own build of it.

This software is based in part on the work of the Independent JPEG Group. Portions of this software are copyright
(c) The FreeType Project (www.freetype.org). All rights reserved.
