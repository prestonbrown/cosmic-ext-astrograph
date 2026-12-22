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

## M3: editor

Done when `cosmic-ext-astrograph edit FILE` opens a picture, every tool draws, and Save writes flattened pixels over
the original.

| Item | Contents | State |
|---|---|---|
| 3a Data | `editor/marks`, `history`, `hit`, `constrain`, `keys`: marks, undo, hit testing, handles, Shift, step numbering, key routing (text editing rules), no interface types | done |
| 3b Renderer | `editor/render`: one renderer for the window and the file; marks on a transparent layer, composited only where they cover; redactions write opaque pixels; crop; `editor/io`, `save::replace` | done |
| 3c Session | `editor/session`, `view`, `chrome`: pointer and key input to marks, zoom and pan, frame for the window, save | done |
| 3d Window | `crates/editor`: libcosmic window, own package and program; `edit` starts it | done |
| 3e Package | `just install`, editor desktop entry ("Open with", hidden from the app list), deb check | done |
| 3g Polish | text editing (`editor/textedit`), per-tool styles sized from the picture, device-pixel canvas, fit margin, JPEG orientation | done |
| 3h Review fixes | safe saving (links, read-only, changed file, no silent replace, other formats to a new name), whole-pixel redaction, drag and undo fixes, save as a worker-thread job, clipboard emptied on Close with Save | done |
| 3f Check | `tools/editor-check.sh`: marks, close prompt, errors, 600 and 1200 px, light and dark, pointer-to-redraw timing in vdesk | done |
| 3i Copy text | `ocr` (Tesseract on stdin/stdout, cancel, runs on a worker), service and editor `holdtext`, card button, editor button, shortcut Ctrl+Shift+C and area tool G; reads flattened pixels with redactions blanked | done |

Interfaces and decisions:

- The editor is a separate package (`crates/editor`) built with `cargo build -p cosmic-ext-astrograph-editor`, so
  libcosmic's feature choices for shared crates (resvg text shaping, zbus on tokio) never reach the service. `just
  build-release` builds both.
- Marks are drawn on a transparent layer and composited over the picture's own bytes only where the layer has
  alpha. Untouched pixels, semi-transparent ones included, stay byte for byte. A redaction writes opaque pixels
  covering whole pixels (rounded outward) and never blends.
- Block redactions: 8 x 8 cells counted from the mark's top left, each gray from the mark's id and the cell alone.
- Saving: PNG keeps its color chunks (`iCCP`, `sRGB`, `gAMA`, `cHRM`, `cICP`) and nothing else; JPEG is re-encoded at
  quality 95 with no metadata; other formats are saved as a PNG beside the original. After a save the window holds
  only the saved pixels.
- Typing into a Text mark: every plain key types; Ctrl+C and Ctrl+S finish the text first and then act on the
  picture; Ctrl+Z drops the current edit; Esc or Ctrl+Enter finishes.

Hand-written test values (picture 20 x 10): a solid redaction from (2.5, 3.5) to (10.5, 6.2) covers pixels
x 2..=10, y 3..=6. A crop from (2.4, 1.6) to (7.5, 5.4) keeps x 2, y 2, width 6, height 3. Red at alpha 128 over
gray 100 gives (178, 50, 50).

## M4: thumbnail and editor together

| Item | Contents | State |
|---|---|---|
| 4a Clipboard hand-over | Service request `hold SIZE` (PNG after the line, at most 64 MiB, same user only, two at a time); `editor::handover` decides where a copy or save goes: the service, else this process while the window is open, else the clipboard is emptied of the file as it was before a redacting save | done |
| 4b Stale cards | A card whose file was replaced or removed goes within 250 ms; a card's Copy and Pin read the file as it is | done |
| 4c Package | Third-party notices cover both programs and the modified `iced_graphics` copy; both build with `--locked` | done |
| 4d Check | `tools/join-check.sh`: card, stopped, killed, two, gone | done |

Decisions: the editor does not start the service; a pin has no copy action, so an old pin cannot copy old pixels.

## One-key captures

`desktop [--copy]` and `window --active [--copy]` take a picture at once, no selection: `compose` (arranging and
enlarging screens), `service::quick`, the keys Shift+Print Screen and Alt+Print Screen. State: done. The `tests/desktop_speed.rs`
timing joins the speed gate.

## Finishing release 1

| Item | Contents | State |
|---|---|---|
| F1 Help | editor menus with the list of keys and About under View, Open; overlay list of keys (`?`, F1) and Copy to clipboard option | done |
| F2 Errors | messages say what to do next; a full disk has its own | done |
| F3 Docs | README, manual, pictures, man page, metainfo | done |

Recording (DESIGN.md, release 2) is not started.

## Known, for later

- Editor: without the service, a copy lasts only while the editor window is open.
- Editor: Open another file starts a second editor window. Animated and 16-bit PNGs, WebP and GIF are saved as a new PNG beside the original. A color profile does not carry from JPEG to PNG or back.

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
