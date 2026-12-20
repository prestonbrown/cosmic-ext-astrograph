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

## M2: the thumbnail

Done when every saved still shows a corner thumbnail that can be copied, pinned, deleted, opened in the editor,
dragged into another app or flicked away.

| Item | Contents | Needs | State |
|---|---|---|---|
| 2a Pure state | `thumb::layout` (card and button rectangles), `thumb::state` (timers, hover, stack of three, slide, swipe versus drag), `pin::state` (move, zoom, double click) | – | done |
| 2b Pictures and files | `thumb::image` (PNG decode and resize), `thumb::actions` (file address list, editor launch, freedesktop trash) | – | done |
| 2c Wayland | `thumb::{shell, screen, paint, drag}`, `pin::window`: one layer surface per screen, drag source, pin window | 2a, 2b | done |
| 2d Service | `Thumbnails` trait: hide before each capture, show after, add after each saved still; "Show thumbnail" in Options | 2c | done |
| 2e Checks | `tools/thumb-check.sh` (15 end-to-end tests in a nested compositor) | 2c, 2d | done |

The thumbnail thread starts at the first card and ends when no card or pin is left. The pin shares the thread.

## One-key captures

`desktop [--copy]` and `window --active [--copy]` take a picture at once, no selection: `compose` (arranging and
enlarging screens), `service::quick`, the keys Shift+Print Screen and Alt+Print Screen. State: done. The `tests/desktop_speed.rs`
timing joins the speed gate.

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
- Delete moves a file to the home trash only; a file on another volume is copied there and removed.
- A drag from a card that ends over nothing leaves the card until its timer runs out.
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

Desktop layout, largest scale S, position = round((x - min x) * S), size = picture size * S / own scale:

| Screens (logical x, y, w, h @ scale) | Slots in the picture (x, y, w, h) | Picture |
|---|---|---|
| 0,0,3440,1440 @1 and 3440,0,1920,1080 @1 | 0,0,3440,1440 and 3440,0,1920,1080 | 5360 x 1440 |
| -1920,0,1920,1080 and 0,-300,2560,1440, both @1 | 0,300,1920,1080 and 1920,0,2560,1440 | 4480 x 1440 |
| 0,0,3440,1440 @1 and 3440,0,4096,1728 @1.25 | 0,0,4300,1800 and 4300,0,5120,2160 | 9420 x 2160 |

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
