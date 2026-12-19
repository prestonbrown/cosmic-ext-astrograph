# Plan

## M1: take a picture

Done when Super + Shift + S and Print Screen open the selection on the real desktop, and a region, window or whole
screen is saved to Pictures/Screenshots and copied to the clipboard.

| Item | Contents | Needs | State |
|---|---|---|---|
| 1a Core | `geometry`, `select`, `naming`, `save`, `settings` | – | done, merged |
| 1b Capture | `capture`: screens, windows, pointer, window positions | – | in progress |
| 1c Shortcuts | `crates/cosmic-shortcuts` | – | done, merged |
| 1d Overlay | Frozen screen, selection, label, magnifier, window highlight | 1a, 1b | |
| 1e Service | Socket, client, clipboard, toolbar and options, timer, first-run offer. Keeps the shortcuts `Receipt` and merges later ones into it | 1c, 1d | |
| 1f Package | .deb, autostart, icon, speed gate, COSMIC checklist | 1e | |
| Review | One review of the whole milestone, then fixes | 1f | |

An item edits only its own modules. A change to a type in `geometry` made by another item is agreed first.

## Interfaces

- **`geometry`** owns `Point` and `Rect` (logical, one screen) and `PixelRect` (picture pixels), with the conversion.
  A pixel is in the picture if the logical rectangle touches it: left and top round down, right and bottom round up,
  then clamp to the picture. The result is never empty.
- **`select`** takes events (`press`, `motion`, `release`, `key`, window list, modifiers) and returns the state to draw
  and, at the end, an outcome: take this region, take this window, take this screen, or cancel, with `copy_only`.
  It holds no Wayland types.
- **`capture`** returns each screen's picture as a shared-memory file plus size, format and transform, so the
  overlay can hand it to the compositor without copying. A separate function turns it into upright RGB for saving.
- **`save`** takes upright RGB pixels and a `PixelRect`.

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
