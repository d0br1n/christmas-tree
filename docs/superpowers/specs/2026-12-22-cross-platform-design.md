# Running on Windows, macOS and more Linux desktops

Date: 2026-12-22. Decided by the user: Windows, macOS and Linux with several desktop environments; public repo
`d0br1n/christmas-tree`; MIT; a GitHub release with a download for each. The user can test on a Windows PC and a Mac.

## Goal and limits
- The same widget everywhere: sits on the desktop below normal windows, takes clicks, drags, double-click, right-click menu.
- Cinnamon must not regress in look, behaviour or cost (20 updates/s, about 8 % of a core, 40 MB budget, MIT-SHM path).
- A system is called *supported* only after someone has used the build on it. Until then the release notes say *untested* or
  *experimental*.

## Approaches
1. **GTK3 everywhere plus a small `platform` module (chosen).** One code base; the OS-specific part is window level, startup,
   single instance and paths. Risk: GTK's Windows and macOS backends only get fixes.
2. Native widget windows (Win32 / AppKit), decorator in GTK. Two more window implementations; GTK is still loaded.
   Fallback for an OS where real-machine tests show that GTK cannot hold placement, clicks or CPU.
3. winit + softbuffer. Fights GTK for the main loop. Rejected.

## Design (calls made by Claude)
- `app/src/platform/{mod,linux,windows,macos}.rs` own everything OS-specific; the rest of the app has no `cfg(target_os)`.
  - **Window placement:** Linux per environment (from the container tests; native Wayland falls back to XWayland or layer-shell).
    Windows: `Utility` hint, no focus on click, `HWND_BOTTOM` enforced on `WM_WINDOWPOSCHANGING`. macOS: `Normal` hint +
    keep-below, all Spaces, no Dock icon.
  - **Single instance:** GApplication on Linux. Windows/macOS: a lock file next to the save file; a second launch asks the
    first to open the decorator. Event-driven, no polling.
  - **Paths:** Linux unchanged. Windows `%APPDATA%\xmas-tree`. macOS `~/Library/Application Support/xmas-tree`.
  - **Start at login:** a check item in the widget's right-click menu on every system (XDG autostart entry, `HKCU` Run key,
    LaunchAgent), because packages cannot set it up for a user. Off until chosen. `install.sh` keeps turning it on.
- **CI:** build and test on Linux, Windows, macOS arm64 and x86_64 for each push; `engine` and `render` golden tests on all.
- **Releases:** tag `v*` builds a draft release with SHA-256 sums:
  - Linux x86_64 (built on Ubuntu 22.04 for an old glibc): `.tar.gz`, `.deb`, `.rpm`, AppImage.
  - Windows x86_64: portable `.zip`, per-user installer.
  - macOS: one `.dmg` for arm64 and one for x86_64.
  Unsigned for now: the notes explain the SmartScreen and Gatekeeper prompts. Licences of bundled libraries ship in the bundle.
- **Not now:** paid signing, Flathub, AUR, staying visible after Win+D (revisit after the Windows test).

## Order
1. Platform module and CI green on every system. 2. Linux desktop recipes. 3. Packaging. 4. Test build to the user (pre-release)
on Windows and macOS. 5. Merge the new decorator UI, measurements, final review, release.
