# Window-behaviour spike results (Task 0)

Date: 2026-12-18. Machine: Linux Mint, Cinnamon 6.6.9 (Muffin), X11, GTK 3.24 (PyGObject).
Screen: 3840x1080 (eDP-1 primary 1920x1080+0+0, HDMI-1-0 1920x1080+1920+0), 2 workspaces.
Spike: `scratch/spike_window.py MODE` (gitignored): undecorated 800x833 window at (200,100), `#0a1230` background, white label.
Input events were generated with the desktop click/drag tools and read from the spike's stdout.

## Results

| Property | `desktop` | `below` | `dock` |
|---|---|---|---|
| (a) Below other windows | PASS | PASS | PASS |
| (b) Survives Show Desktop | **PASS** | **FAIL** (`_NET_WM_STATE_HIDDEN`, `WM_STATE` Iconic) | PASS |
| (c) Not in taskbar / alt-tab (SKIP_TASKBAR + SKIP_PAGER) | PASS (state flags) | PASS (state flags) | PASS (state flags) |
| (d) On all workspaces | PASS (see note) | PASS (`wmctrl` desktop `-1`) | PASS (see note) |
| (e) press / drag / double / right reach the window | PASS | PASS | PASS |
| (f) Survives `cinnamon --replace` | deferred to Task 15 (needs user consent) | deferred | deferred |

Notes:
- (a) Stacking order from `xprop -root _NET_CLIENT_LIST_STACKING` (bottom to top). With an xterm opened over the spike window, the xterm was appended at the top and the spike stayed below it, directly above the two `nemo-desktop` windows (`0x2e00007`, `0x2e00003`) and below normal windows, in all three modes.
- (b) With `wmctrl -k on`: `desktop` and `dock` have no `HIDDEN` in `_NET_WM_STATE`, `WM_STATE` is Normal. `below` gets `_NET_WM_STATE_HIDDEN` and `WM_STATE` Iconic (it is minimised by Show Desktop). `wmctrl -k off` restored every state.
- (c) `_NET_WM_STATE` includes `SKIP_PAGER, SKIP_TASKBAR` in all three modes. Not visually checked in the panel window list or alt-tab.
- (d) `wmctrl -l` shows desktop `-1` only for `below` (`_NET_WM_DESKTOP = 4294967295`). For `desktop` and `dock` the window has no `_NET_WM_DESKTOP` and `wmctrl` prints `0`, but it is still on all workspaces: `_NET_WM_STATE_STICKY` is set, and after `wmctrl -s 1` the window's pixels were still present on workspace 2 (sampled root pixels = `(10,18,48)`). Treat the literal `-1` test as a false negative for these two types. Workspace was restored with `wmctrl -s 0`.
- (e) Each mode printed `press`, `drag` (many motion lines), `double` and `right`. Muffin did not steal the clicks, including for `desktop` (the spike window stacks above `nemo-desktop`, so it covers desktop icons beneath it).
- Gotcha found: `set_app_paintable(True)` stopped GTK from painting the CSS background (the window rendered black). Do not set it unless drawing the background yourself.

## Chosen mode: `desktop`

It passes (a) to (e), including the mandatory (b), and the brief prefers it. `below` fails (b), so it is not acceptable. `dock` also passes, but `desktop` is the semantically right type for desktop widgets and is excluded from the taskbar, alt-tab and Show Desktop by design.

### Recipe for Task 15 (GTK3)

```
window.set_decorated(false)
window.set_type_hint(gdk::WindowTypeHint::Desktop)
window.set_skip_taskbar_hint(true)   // gets SKIP_TASKBAR/SKIP_PAGER; already implied but harmless
window.set_skip_pager_hint(true)
window.stick()                       // STICKY state
window.set_keep_below(true)          // harmless; Muffin keeps DESKTOP type at the bottom
// do NOT call set_app_paintable(true) unless painting the background yourself
// request BUTTON_PRESS | BUTTON_RELEASE | POINTER_MOTION | BUTTON1_MOTION masks on the event box
```

Note: the spike for `desktop` mode set only the type hint (as the brief says); the resulting state already had SKIP_PAGER, SKIP_TASKBAR and STICKY. The extra calls above were not tested in combination, so Task 15 should confirm the state with `xprop` after adding them.

## Open item for the user
- (f) Cinnamon-restart survival was not run (it needs `cinnamon --replace`, which restarts the user's desktop). Task 15 should check it with the user's consent.

## Addendum (2026-12-20, Task 16b): chosen mode is now `dock` + keep-below

Bug found in the user's live test: with the `desktop` type the desklet shares Muffin's DESKTOP layer with `nemo-desktop`.
Clicking the empty desktop activates nemo-desktop and Muffin raises it above the desklet (hides the tree, and right/double
click go to Nemo). Reproduced: `wmctrl -i -a <nemo id>` turned `[.., nemo, xmas-tree, ..]` into `[.., xmas-tree, nemo, ..]`.

Fix (candidate 1 of the brief): `set_type_hint(Dock)` + `set_keep_below(true)` + `stick()` + skip taskbar/pager.
Muffin puts a keep-below dock in the BOTTOM layer, above the DESKTOP layer, so nemo-desktop can never cover it. Event-driven,
no timers. No `_NET_WM_STRUT*` set (checked with xprop), `_NET_WORKAREA` unchanged (`0,0,1880,1080`) with the window running.
The `desktop` type is therefore no longer used (the recipe above is superseded for the type hint only).

State of a `dock` window (xprop): `_NET_WM_WINDOW_TYPE_DOCK`; `_NET_WM_STATE` = `SKIP_PAGER, SKIP_TASKBAR, BELOW, STICKY`;
`_NET_WM_DESKTOP` = 4294967295 (all workspaces; the literal `-1` that `wmctrl` shows).

Stacking checks (`_NET_CLIENT_LIST_STACKING`, bottom to top; ours `0x5200003`, nemo-desktop `0x2e00003`, Firefox `0x5000003`):

| Step | `desktop` (old) | `dock` + keep-below (new) |
|---|---|---|
| start | `.. nemo, ours, firefox ..` | `.. nemo, ours, firefox ..` |
| after `wmctrl -i -a <nemo>` | `.. ours, nemo, firefox ..` **(covered)** | `.. nemo, ours, firefox ..` |
| `wmctrl -k on` | unchanged (still covered) | unchanged, ours above nemo |
| `wmctrl -k off` | unchanged (still covered) | unchanged, ours above nemo |
| nemo activated again | still covered | ours above nemo |
| after Cinnamon restart (`RestartCinnamon false`, twice; Cinnamon re-execs in place, its CalendarServer was re-activated each time) | n/a | ours above nemo; again after nemo activation |

| Check | `dock` + keep-below result |
|---|---|
| (a) below normal windows, above nemo-desktop, also after nemo activation, Show Desktop on/off, Cinnamon restart | PASS (order above) |
| (b) survives Show Desktop | PASS (`WM_STATE` Normal, no `HIDDEN`, with `wmctrl -k on`) |
| (c) SKIP_TASKBAR + SKIP_PAGER | PASS (state flags; docks are not in alt-tab) |
| (d) all workspaces | PASS (`STICKY`, `_NET_WM_DESKTOP` = 0xffffffff) |
| (e) press / drag / double / right | event mask unchanged (BUTTON_PRESS, BUTTON_RELEASE, BUTTON1_MOTION on the window); real-mouse check is the controller's with the user. Spike (Task 0) passed (e) for `dock`. |

Not checked (no input injection allowed): clicking the window, the context menu popup and the decorator window with the `dock` type.
