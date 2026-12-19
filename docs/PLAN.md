# Plan

## M1: take a picture

Done when Super + Shift + S and Print Screen open the selection on the real desktop, and a region, window or whole
screen is saved to Pictures/Screenshots and copied to the clipboard.

| Item | Contents | Needs | State |
|---|---|---|---|
| 1a Core | `geometry`, `select`, `naming`, `save`, `settings` | – | done, merged |
| 1b Capture | `capture`: screens, windows, pointer, window positions | – | done, merged |
| 1c Shortcuts | `crates/cosmic-shortcuts` | – | done, merged |
| 1d Overlay | `overlay`: frozen screen, selection, label, magnifier, window highlight | 1a, 1b | done, merged |
| 1e Service | `service`, `client`, `clipboard`, `main`: socket, whole-screen and window captures end to end, RGBA saving, key set-up and removal. Keeps the shortcuts `Receipt` and merges later ones into it | 1a–1c | done, merged |
| 1g Toolbar | Toolbar, Options and timer over the overlay; joins overlay and service (`Selector` trait); writes `last_region`; `screen` without a name uses the active window's screen (the pointer's screen cannot be known without showing a surface); first-run offer | 1d, 1e | done |
| 1f Package | .deb, autostart, icon, speed gate, COSMIC checklist | 1g | done |
| Review | One review of the whole milestone, then fixes | 1f | done |

An item edits only its own modules. A change to a type in `geometry` made by another item is agreed first.

## Known, for later

- `Screen::show` failing part-way drops the remaining `Pending` surfaces without destroying them.
- A selection in progress restarts on a screen change, not only one still opening.
- Window mode saves the window as it is at the click, not as frozen.
- The idle service wakes once a second, and `fc-match` runs at every opening without a time limit.
- Rules written twice: shared-memory buffers, the config folder lookup (one accepts a relative path).
- SIGTERM between a selection and its file being written could lose the picture: `serve.rs` does not join the
  worker.
- The magnifier can skip an update when its buffers are busy.
- The lock file is unlinked when the claim is dropped, so two services could start in a tiny window.
- An overlay thread panic is caught per task and the connection is made again; no test forces it.
- The accept loop pauses after a failed `accept`; no test forces a failure.

## Interfaces

- **`geometry`** owns `Point` and `Rect` (logical, one screen) and `PixelRect` (picture pixels), with the conversion.
  A pixel is in the picture if the logical rectangle touches it: left and top round down, right and bottom round up,
  then clamp to the picture. The result is never empty.
- **`select`** takes events (`press`, `motion`, `release`, `key`, window list, modifiers) and returns the state to draw
  and, at the end, an outcome: take this region, take this window, take this screen, or cancel, with `copy_only`.
  It holds no Wayland types.
- **`capture`** returns each screen's picture as a shared-memory file plus size, format and transform, so the
  overlay can hand it to the compositor without copying. A separate function turns it into upright RGB for saving.
- **`save`** takes upright RGB pixels and a `PixelRect`. Windows with rounded corners need RGBA as well (1e).
- **`overlay`** has one long-lived connection and one blocking call that opens on every screen, captures, runs the
  selection and returns the outcome with the pictures it captured. It runs on its own thread; another thread can abort it.
  It knows nothing about files, the clipboard or the socket.
- **`service`** calls the overlay through a small trait, so each can be tested alone.

## Test values, worked out by hand

Logical to pixels, picture 3440 × 1440 unless noted:

| Scale | Logical rect (x, y, w, h) | Pixels (x, y, w, h) |
|---|---|---|
| 1 | 10, 20, 300, 200 | 10, 20, 300, 200 |
| 1.25 (5120 × 2160) | 100, 40, 80, 8 | 125, 50, 100, 10 |
| 1.25 (5120 × 2160) | 1, 1, 1, 1 | 1, 1, 2, 2 |
| 1.5 | 10, 10, 10, 10 | 15, 15, 15, 15 |
| 2 | 0.5, 0.5, 1, 1 | 1, 1, 2, 2 |
| 1 | 3430, 1430, 50, 50 | 3430, 1430, 10, 10 |
| 1 | 5, 5, 0, 0 | 5, 5, 1, 1 |

Names: 2026-12-18 20:42:10 gives `Screenshot 2026-12-18 at 20.42.10.png`; if it exists,
`Screenshot 2026-12-18 at 20.42.10 (2).png`, then `(3)`.
- `region` and `window` answer before the overlay opens, so without a compositor they exit 0 and only the log has the
  error. `screen` reports it.
