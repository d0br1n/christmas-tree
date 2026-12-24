# Christmas tree

An animated Christmas tree, drawn entirely in text glyphs, that lives on your desktop. It sits below your other windows
with snow, twinkling lights and the odd shooting star, and you can decorate it yourself. For Windows, macOS and Linux;
written in Rust with GTK 3.

## Download

Get the file for your system from the [Releases page](https://github.com/d0br1n/christmas-tree/releases):

| System | File |
|---|---|
| Windows 10/11 | `...-windows-x86_64-setup.exe` (installer, no administrator rights) or `...-windows-x86_64.zip` (portable) |
| Mac with Apple silicon, macOS 11 or later | `...-macos-arm64.dmg` |
| Mac with an Intel processor, macOS 11 or later | `...-macos-x86_64.dmg` |
| Debian, Ubuntu, Mint | `..._amd64.deb` |
| Fedora | `...x86_64.rpm` |
| Any Linux | `...-x86_64.AppImage`, or `...-linux-x86_64.tar.gz` (uses your GTK 3) |

Linux needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 or newer).

**Windows and macOS are experimental.** Automatic tests install each download on a clean machine, start it and open the
decorator, but that does not show how it behaves on a desktop in daily use. The Intel Mac build has never been tried on
a real Mac.

### First start

- **Windows:** the files are not signed, so Windows shows "Windows protected your PC". Choose **More info**, then **Run
  anyway**. Smart App Control, on PCs that have it on, blocks the program.
- **macOS:** the app is not notarised by Apple, so the first start is refused. Drag **Xmas Tree** into **Applications**,
  open it from there and close the warning. Then open **System Settings > Privacy & Security**, scroll down and click
  **Open Anyway**.
- **Linux:** install the package with `sudo apt install ./xmas-tree_*_amd64.deb` or
  `sudo dnf install ./xmas-tree-*.x86_64.rpm`, then start *Christmas tree* from the application menu. Make the AppImage
  executable (`chmod +x`) and run it. In the unpacked tar.gz, run `./install.sh`.

None of the downloads starts the tree at login until you choose **Start at login** in its right-click menu (or tick it
in the Windows installer).

## What it does
- **Drag** on the tree to rotate it.
- **Double-click** opens the **decorator**: a normal window with the tree on the left and, on the right, a chest with
  five drawers, one open at a time:
  - *Ornaments*: drag one onto a branch, or press it to hang it. Select an ornament on the tree and a tag shows its
    name, with colours, Remove and Done; drag it to move it.
  - *Tinsel & strings*: pick a brush, then press and hold on the tree to paint tinsel or a light string while it turns.
  - *Lights*, *Tree* (turning, tidy or wild, the tinsel it comes with) and *Snow & sky*: the settings.

  *Decorate for me* hangs a new set of ornaments. *Take all down* removes them all, and its button then offers *Put it
  all back* until you change the ornaments or strands, or close the window. While the decorator is open the desklet on
  the desktop is frozen.
- **Right-click** menu: **Decorate…** (opens the decorator), **Spin slowly** (the tree turns by itself; the state
  is saved and restored at login), **Move** (the next drag moves the window), **Start at login** and **Quit**.
- Only one copy runs: starting `xmas-tree` again tells the running one to open the decorator, then exits (on macOS,
  opening the app again does the same).
- On macOS the running tree has no Dock tile of its own, but the Dock lists it among its recent apps; that section can
  be turned off in the Dock settings.
- Everything (settings, ornaments, strands, the window position, spin on/off) is saved to `tree.json`, about 1 s after
  each change and on quit. A file that cannot be read is renamed to `tree.json.bad` and the default tree is used. It is
  in `~/.config/xmas-tree/` on Linux, `%APPDATA%\xmas-tree\` on Windows and
  `~/Library/Application Support/xmas-tree/` on macOS (`$XDG_CONFIG_HOME/xmas-tree/` when that is set).

## Linux desktops

Tested on 2026-12-22 in containers: X11 desktops on a virtual X server (Xvfb), Wayland compositors nested inside one,
with injected mouse input, software rendering and one 1920 x 1080 screen. Debian 13 packages; sway also on Arch.
Nobody has tried these on real hardware yet, except Cinnamon on Linux Mint.

| Desktop | Status | How the widget stays on the desktop, and the limits |
|---|---|---|
| Cinnamon (X11) | Works | `Dock` window kept below. |
| Xfce, MATE (X11) | Works | The same. |
| GNOME on Xorg, Mutter | Works | The same. The desktop-icons extension did not run in the test, so it is untested there. |
| KDE Plasma (X11), Openbox with pcmanfm | Works | `Desktop` window, raised again when the desktop icons cover it (no polling). |
| KDE Plasma (Wayland) | Works | layer-shell; needs `libgtk-layer-shell0`. *Move*: the tree jumps to its new place when you let go. |
| sway, labwc | Works | The same. *Show Desktop* was not tested (sway has none, labwc's did not react in the test). |
| GNOME on Wayland | Works with limits | Through XWayland. With the desktop-icons extension (Ubuntu has it on) the widget gets **no clicks**: run `xmas-tree` again to open the decorator; *Move*, the menu and dragging to turn do not work then. |
| Wayland compositor with layer-shell, but no `libgtk-layer-shell0` | Not supported | Falls back to XWayland; on sway the tree then floats like an ordinary window, ignores its saved place and *Move*, and takes clicks unreliably. Install the library. |
| i3 and other tiling window managers (X11) | Not supported | The tree floats **above** the tiled windows, including the decorator. It reserves no space. Only i3 was tried. |
| Weston, other Wayland compositors without layer-shell (except GNOME) | Not supported | An ordinary window. On Weston *Move* does nothing, and after trying it a click in the menu can hit another entry, including *Quit*. |

Hyprland was not tested (it did not start in a container). The library is loaded when the program starts, so one binary
runs with or without it: `sudo apt install libgtk-layer-shell0` (Fedora, Arch: `gtk-layer-shell`). Setting
`GDK_BACKEND` to a single backend (`x11` or `wayland`) overrides the automatic choice.

**Start at login** writes `~/.config/autostart/xmas-tree.desktop`. Full desktops (Cinnamon, GNOME, KDE, Xfce, MATE)
run such entries; a window manager or compositor started on its own may not. i3 does it through `dex`, which its
default config calls when installed, and Openbox runs its autostart files only when started by `openbox-session`. On
sway, labwc and others, if the tree does not come back after logging in, start `xmas-tree` from the compositor's own
config (sway: `exec xmas-tree`; labwc: a line `xmas-tree &` in `~/.config/labwc/autostart`).

## Building from source

The program is in `desklet/`: a borderless 800 x 833 window below all other windows, with the animation running at 20
updates per second. The tree engine and the renderer are Rust ports of `xl/tree_xl.js`, checked against golden frames
produced by the JS engine. Binary: `xmas-tree`. GApplication id: `io.github.xmastree.Desklet`. Design and decisions:
`docs/superpowers/specs/2026-12-18-cinnamon-desklet-design.md` and
`docs/superpowers/specs/2026-12-22-cross-platform-design.md`.

The steps below are for Linux. For Windows and macOS, `.github/actions/setup-gtk` fetches the GTK to build against and
`packaging/` makes the downloads.

### Build prerequisites
- The Rust toolchain (via [rustup](https://rustup.rs)); the crates are `engine`, `render` and `app` in one
  workspace under `desklet/`.
- GTK3 development files: `sudo apt install libgtk-3-dev` (this also pulls in Cairo, Pango and glib).
- `libX11.so` and `libXext.so` must exist as development symlinks, because the frame upload uses MIT-SHM through
  raw FFI (`-lX11 -lXext`). `libgtk-3-dev` normally brings in `libx11-dev` and `libxext-dev`, which provide them;
  if the link step says `cannot find -lX11` or `-lXext`, run `sudo apt install libx11-dev libxext-dev`.
- Node is needed only for `tools/dump_golden.js` (regenerating the golden frames).

### Build, install, uninstall
```
cd desklet
./install.sh              # cargo build --release, then install
./install.sh --uninstall  # remove the binary and the autostart entry
```
`install.sh` copies the binary to `~/.local/bin/xmas-tree` and writes `~/.config/autostart/xmas-tree.desktop`
(`Type=Application`, `Name=Christmas tree`, `NoDisplay=true`, `X-GNOME-Autostart-enabled=true`), so the widget
starts at the next login. The entry's `Exec=` is the full path `$HOME/.local/bin/xmas-tree`, because `~/.local/bin`
is not always on `PATH` in the session when autostart runs. No root is needed. Run it again to update; `--skip-build`
installs the binary that is already built. Start it right away with `~/.local/bin/xmas-tree &`.

`--uninstall` removes the two files, stops a running copy that was started from the installed path, and **keeps the
save file** `~/.config/xmas-tree/tree.json` (delete it by hand to start again from the default tree).
A plain build without installing: `cd desklet && cargo build --release`, binary at `desklet/target/release/xmas-tree`.

Tests: `cd desklet && cargo test --release` (the render crate's golden test must stay exact).

The decorator's font is Gabarito (SIL OFL 1.1, `desklet/app/fonts/`), built into the binary and used by this program only;
nothing is installed. Windows and macOS need it as files, which are kept in `%LOCALAPPDATA%\xmas-tree\fonts` and
`~/Library/Caches/xmas-tree/fonts`. If it cannot be loaded, the system's
sans-serif font is used.

### Performance decisions (user decisions, 2026-12-20)
- **20 updates per second.** The user compared the widget side by side with 10 per second
  (`tools/side-by-side.sh`) and chose 20. A still tree costs about 7.6 to 8 % of one core on AC (the widget plus the
  extra load it puts on Xorg and cinnamon). That is above the spec's original 3 % target, and the user accepted it.
- **No GPU acceleration.** It was considered and declined: an OpenGL context alone costs about 67 MB of resident
  memory on this laptop.
- **One bounding box per frame, through MIT-SHM.** On this Xorg/Muffin setup the display cost follows the number
  of rectangles, not their area, so each frame goes to X as a single bounding-box rectangle (the other modes remain
  available through `XMAS_DAMAGE`).

### Resource use
The current version has not been measured yet; the 7.6 to 8 % above is from an earlier build on Cinnamon. These are the
targets, to be checked with `tools/measure.sh`:

| Situation | Target |
|---|---|
| Tree still, 20 updates/s, widget + extra Xorg + extra cinnamon (% of one core) | about 8 % |
| Spin slowly on (same sum) | 10 % |
| Resident memory (RSS, widget process) | 40 MB |
| Login to first frame | 1 s |

### Developer knobs and tools
Environment variables, read by the binary:

| Variable | Effect |
|---|---|
| `XMAS_SPIN=1\|0` | Force spin on or off, whatever the save file says. |
| `XMAS_STATS=1` | Print the first-paint time and, once a second, the frame and paint counts to stderr (read by `tools/measure.sh`). |
| `XMAS_TREE_TRACE=1` | Print one line when the first frame is drawn, with the milliseconds since the program started. |
| `XMAS_FPS_DIV=N` | N from 1 to 8 (default 1): draw only every Nth frame, so `20 / N` updates per second; the animation speed stays the same. |
| `XMAS_INSTANCE=name` | `[a-z0-9]{1,16}`: append `.dev_name` to the application id, so a second copy runs next to the first instead of forwarding to it. Give it its own `XDG_CONFIG_HOME`. |
| `XMAS_NO_SHM=1` | Send frames through GTK's redraw instead of MIT-SHM. |
| `XMAS_DAMAGE=tiles\|bounds\|bands:H:G` | Pick the damage rectangles sent each frame (default `bounds`, one bounding box). |

Several of them change the save file on the next change, so point `XDG_CONFIG_HOME` at a scratch directory when
trying them.

Tools (`tools/`):
- `side-by-side.sh [DIV]` runs two copies next to each other, one at 20 and one at `20 / DIV` updates per second
  (default 10), each with its own scratch config, to compare smoothness by eye. Enter or Ctrl-C stops them.
- `measure.sh MODE` measures CPU (the widget, plus the extra CPU in Xorg and cinnamon), memory and the time to
  the first frame. Modes: `baseline`, `still`, `spin`, `ab` (alternating baseline and widget runs). It shows the
  power state with every result, because "% of one core" swings with the clock; compare only like with like.
- `compare/` is the look check: `compare/make.sh` renders the Rust side to PNG and `compare/index.html` shows it
  next to the browser prototype (see the comments in those files).
- `dump_golden.js` and `make_golden_scenarios.js` produce the golden frames the Rust renderer is tested against.

## The web prototype (`xl/`, `small/`)

The tree began as a web page, meant for a Christmas-card app that was dropped in favour of the desktop widget. The page
stays as the reference the widget is checked against; the sections below are about it, not about the widget.

### Layout
- `xl/`    160x100 animated, interactive tree
  - `tree_xl.js`  engine + generator (pure function of settings + frame index, seeded RNG)
  - `page.html`   page template; `build.js` inlines the engine into `index.html`, runs the tests, writes `tree_xl_plain.txt`
  - `index.html`  the built single-file page (this is what is published)
  - Build: `cd xl && node build.js` (about 35 s, mostly the ornament-sweep and sky-statistics tests)
- `small/` 70x49 first version: `python3 build_html.py` (imports `tree2.py`, writes `tree.html`)

### Decisions to keep
- Everything is a character grid with glyphs on top. Coloured cell fills behind glyphs are wanted (the user
  preferred them). The smooth shaded sphere behind baubles was tried and rejected; do not bring it back.
- Animation is a pure function of the frame index (no call history) so the same frames can be exported to a GIF.
  Base loop 240 frames (12 s at 20 fps). Sky events use the absolute frame; loop-safe clips via
  `tree.frame(i, {loop: 240, loopFrom: A})`.
- UI overlays (selection ring, snap outline, tinsel brush cursor) never appear in plain `frame(i)` / `draw(i)`.

### Features in xl/
Spin the tree, drag ornaments (baubles, bells, candy canes, stars, gingerbread, ...), select / recolour /
remove, paint tinsel and light strings while the tree turns, tinsel width 1-5, any tinsel colour (picker),
tidy-to-wild slider, snow / lights / colour scheme controls, brush cursor matching tinsel width and colour,
smooth ornament fade while spinning, sky events: random shooting stars, rare star shower (same side,
varied angles, scattered starts) and rare aurora, with "now" buttons.

### Tuning
Sky rates and shower density: constants at the top of the sky section in `tree_xl.js`
(`SKY_RATES`, `SHOWER_METEORS`, `SHOWER_FRAMES`, `SHOWER_EVEN`).
Default (Rare) average gaps: shooting star ~32 s, shower ~4.5 min, aurora ~10 min.

### Page API (`window.tree`)
`frame`, `draw`, `toText`, `set`, `state`, `addOrnament`, `play`, `pause`, `seek`, `triggerShootingStar`,
`triggerShower`, `triggerAurora`, `engine` (pick, strands, snapPreview, skySchedule, skyEventInfo, ...).

### Not done / known gaps
- GIF export itself (the API is ready for it).
- Real touch / phone testing, painted strands do not follow the tidy-to-wild slider,
  ornaments do not swing, rotation is about 12-15 fps while dragging in a headless browser.
- Ornaments deep in the foliage now only show as faint glimpses from the side (the price of removing pop-in).

## Licence
MIT, see `LICENSE`. Bundled parts keep their own licences: the fonts in `desklet/render/fonts/` (JetBrains Mono under
the OFL, DejaVu under its own licence) and `desklet/app/fonts/` (Gabarito under the OFL), and code derived from ARM's optimized-routines (`desklet/engine/licenses/`).
