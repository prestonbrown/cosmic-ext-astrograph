# Astrograph

Screenshots for the COSMIC desktop. It takes a picture of a region, a window or a whole
screen, saves it as a PNG and copies it to the clipboard. A small thumbnail appears after each
picture, and a markup window lets you draw on it and black out parts.

This is an early version (0.1.0). So far it has only been tested in a nested COSMIC
compositor, not on a real desktop.

![A region selected over a frozen screen, with the toolbar below it](docs/images/region.png)

![Window mode: the window under the pointer is highlighted](docs/images/window.png)

![The Options panel: save folder, timer, pointer, remember last selection](docs/images/options.png)

The pictures use a made-up window.

## Thumbnail, pin and editor

![The thumbnail in the bottom right corner, with Copy, Pin and Delete](docs/images/thumbnail.png)

After a still is saved, a thumbnail of it slides in at the bottom right of that screen and goes
away after 5 seconds.

- **Hover** keeps it and shows Copy, Copy text, Pin and Delete.
- **Click** it to open the picture in the editor. The thumbnail goes.
- **Drag** it into another app to drop the file there.
- **Swipe** it to the right to dismiss it.
- Up to three stack. Thumbnails are not in later captures.
- If the file is replaced or removed while its thumbnail is up, the thumbnail goes.

![A pin: the picture on top of other windows](docs/images/pin.png)

**Pin** keeps the picture above other windows. Drag it to move it, scroll to resize it, and
double-click to close it. Click it and press Esc to close it too.

![The editor with a redaction, an arrow and a rectangle](docs/images/editor.png)

The **editor** opens from a thumbnail, from `cosmic-ext-astrograph edit FILE`, or from "Open with" on
a picture.

- Tools: select, arrow, line, rectangle, ellipse, pen, highlighter, text, numbered step, redact, crop,
  and a tool (G) that copies the text in a dragged area.
- **Redact** paints solid blocks, or random gray blocks that use nothing from the picture.
- Ctrl+Z and Ctrl+Shift+Z undo and redo. Ctrl+C copies, Ctrl+S saves over the original, and
  Ctrl+Shift+S saves under another name.
- **Copy text** (toolbar, or Ctrl+Shift+C) copies the text in the whole picture. It reads the result with
  redactions already drawn in, so text under a redaction is never read.
- Closing with unsaved marks asks to Save, Discard or Cancel.
- A saved redaction replaces the pixels in the file. Nothing under it is kept.

The service keeps a picture copied or saved in the editor on the clipboard after the editor
closes. If the service is not running, the picture stays only while the editor is open. A save
with a redaction then empties the clipboard if it still holds the original picture.

## What it does

- **Region.** The screen freezes and dims. Drag a rectangle; releasing takes the picture. The
  size in pixels shows beside the pointer. The Z key shows a magnifier for exact edges.
- **Window.** Press Space to switch to window mode, or run `cosmic-ext-astrograph window`. The
  window under the pointer is highlighted and a click takes it. The picture is the window's own
  contents, so anything covering it is left out, and its shadow is not included.
- **Screen.** Press Enter with no region drawn, use the Screen button, or run
  `cosmic-ext-astrograph screen [NAME]`. Without a name, the screen of the active window.
- **Desktop, at once.** `cosmic-ext-astrograph desktop` takes every screen in one picture, arranged as the
  screens are, with no selection screen. Screens with different scales are enlarged to the largest scale; where no
  screen is, the picture is transparent.
- **Active window, at once.** `cosmic-ext-astrograph window --active` takes the window that has the focus, its own
  contents even where others cover it. With no focused window nothing is saved and a notification says so.
  Both take `--copy` to copy without saving. They ignore the timer, and a key held down or pressed twice quickly
  takes one picture.
- **Timer.** None, 5 s or 10 s. The frozen picture goes away, a countdown shows on the live
  screen, and the picture is taken at zero.
- **Clipboard.** Every picture is also copied to the clipboard, as a PNG. Hold Ctrl when you
  release or click to copy only and save no file.
- **Options**, in the toolbar (or press O): where to save, the timer, show pointer, and
  remember the last selection.
- Files are named `Screenshot 2026-12-18 at 20.42.10.png`, with ` (2)` added when the name is
  taken. No window titles or user names go into the file.

Pictures are saved at the screen's real pixels, whatever its scale. A region stays on one screen.

## Install

Download `cosmic-ext-astrograph_0.1.0_amd64.deb` from the
[releases page](https://github.com/prestonbrown/cosmic-ext-astrograph/releases) and install it:

```sh
sudo apt install ./cosmic-ext-astrograph_0.1.0_amd64.deb
```

The release page also has `SHA256SUMS`. The package is built on Ubuntu 24.04 and its install and
removal are checked on Ubuntu 24.04 and Debian 13 (amd64). It is a COSMIC program, so it does
nothing useful elsewhere.

The service starts with your next COSMIC session. To use it now, run
`cosmic-ext-astrograph region`; the first run starts the service.

### Build from source

You need a Rust toolchain that supports edition 2024, `just`, `pkg-config`, and the development
packages `libxkbcommon-dev` and `libwayland-dev`.

```sh
git clone https://github.com/prestonbrown/cosmic-ext-astrograph
cd cosmic-ext-astrograph
just package                       # builds ../cosmic-ext-astrograph_<version>_amd64.deb
sudo apt install ../cosmic-ext-astrograph_*_amd64.deb
```

`just build-release` builds the service and the editor window (`cosmic-ext-astrograph-editor`) in
`target/release/`. `just install` copies the
files under `/usr`. A package built on a newer distribution needs that distribution's C library
(glibc); the release package is built on Ubuntu 24.04 for that reason.

## Keys

The first time the service starts, a notification asks "Use Super+Shift+S and Print Screen for
screenshots?". COSMIC shows no buttons on it: clicking it opens a selection, where a line in the
toolbar area asks the same with **Set up** and **Not now**. Closing the notification with its X
counts as Not now; letting it expire does not. **Set up** does what
`cosmic-ext-astrograph keys install` does; **Not now** never asks again. Answering in the
selection removes the notification, and a selection that shows the line stops the notification.
Letting it expire leaves the question open: it is posted again at the next service start, at most three starts in all. Nothing is asked when the keys are already set up.

| Key | Runs |
|---|---|
| Super + Shift + S | `cosmic-ext-astrograph region` |
| Print Screen | the same: COSMIC's Screenshot action is pointed at Astrograph |
| Shift + Print Screen | `cosmic-ext-astrograph desktop` |
| Alt + Print Screen | `cosmic-ext-astrograph window --active` |

Print Screen runs Astrograph while it is installed. Without the program it runs what the
Screenshot action ran before, or COSMIC's own `cosmic-screenshot` if you had no override. A
selection you cancel does not start that fallback. Super+Shift+S does the same only when it
replaced a command of yours; a key that was free does nothing without the program.

A key that is already bound is left alone. `keys install --replace` takes it anyway, and
`keys install --mac` also binds Super+Shift+3 (desktop), 4 (region) and 5 (region); COSMIC uses
those to move a window to a workspace.

**To undo it:** run `cosmic-ext-astrograph keys remove`. It restores what the keys and the
Screenshot action were before, from a record in `~/.local/state/cosmic-ext-astrograph/`, however
many times you ran `keys install` and from wherever. An entry you changed yourself since is left
as you set it, and the record stays until nothing is left over; `keys status` lists those.
`keys status` also shows what is bound. By hand, in
`~/.config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/`, delete the Astrograph line from
`custom` and the `Screenshot:` line from `system_actions`.

**Run `keys remove` before you uninstall the package.** It is a recommendation, not a
requirement: if you uninstall first, Print Screen still takes a screenshot (your earlier command
or `cosmic-screenshot`), but the Astrograph entries stay in the two files until you delete the lines by hand or
reinstall the program and run `keys remove`.

`keys install` reads both files and the record before it writes anything, and stores the record
first. If a write fails, the files go back to what they were. COSMIC Settings can write the same
files: if it does so while `keys install` or `keys remove` is working, the change is read again and
the command starts over from the new content; a write landing in the few microseconds between the
last read and the swap is lost.

While selecting:

| Key | Does |
|---|---|
| Drag, release | Take that region |
| Space | Switch between region and window |
| Hold Space while dragging | Move the region |
| Hold Shift / Alt while dragging | Lock one direction / resize from the center |
| Hold Ctrl on release or click | Copy only, save no file |
| Arrows, Shift + arrows | Nudge a drawn region by 1 / 10 pixels |
| Enter | Take the whole screen, or the drawn region |
| Tab | In window mode, pick the next window under the pointer |
| F6 | Move the keyboard to the toolbar and back |
| O | Open and close Options |
| Z | Show or hide the magnifier for this selection |
| Esc | Close Options, then cancel |

With the focus on the toolbar, Tab, Shift+Tab and the arrows move, and Enter and Space press.
Pressing the shortcut again also closes the selection.

## Commands

```
cosmic-ext-astrograph serve             run the service (the autostart entry does this)
cosmic-ext-astrograph region            open the selection; again to close it
cosmic-ext-astrograph window            open it in window mode
cosmic-ext-astrograph screen [NAME]     take a whole screen, print the saved file
cosmic-ext-astrograph desktop [--copy] every screen in one picture, at once
cosmic-ext-astrograph window --active [--copy]   the focused window, at once
cosmic-ext-astrograph cancel | status | quit
cosmic-ext-astrograph keys install [--replace] [--mac] | remove | status
cosmic-ext-astrograph --version | --help
```

`region`, `window`, `screen`, `desktop` and `window --active` start the service when none is running. `quit` stops it, and it
starts again at your next login or the next `region`. The launcher entry in the app menu has
actions for region, window and screen. `man cosmic-ext-astrograph` has the details.

## Where things are

| Where | What |
|---|---|
| `~/Pictures/Screenshots/` | Saved pictures (the Pictures folder from your user directories) |
| `~/.config/cosmic-ext-astrograph/settings.ron` | Options, the last region, whether the key offer was answered |
| `~/.local/state/cosmic-ext-astrograph/` | The service log (timings and errors, no window titles or picture contents) and the record `keys remove` reads |
| `$XDG_RUNTIME_DIR/cosmic-ext-astrograph.sock` | The service's socket |

`settings.ron` also has `copy_to_clipboard`; set it to `false` to stop copying saved pictures.
The Options panel's **Show magnifier** switch is `show_magnifier` (default off): it shows the
magnifier beside the pointer from the start of every selection. Z flips it for one selection.
`copy_to_clipboard` is not in the panel.

## What it connects to

Nothing on the network. The program talks to:

- the Wayland compositor, to capture screens and windows and to put the picture on the clipboard;
- its own service, over the socket above;
- the session D-Bus, for a notification when a capture fails, and for the folder chooser of the
  desktop portal when you pick **Other folder**.

## Known limits

- COSMIC only. It uses COSMIC's capture and window-list protocols.
- No Flatpak: cosmic-comp refuses capture and overlay surfaces to sandboxed apps.
- A region stays on one screen.
- **Other folder** closes the selection to open the folder chooser; press the key again afterward.
- Every picture also goes to the clipboard, so a clipboard history keeps it.
- Not yet checked on a real COSMIC session: two screens with different scales, unplugging a
  screen during a selection, HDR and night light. The list is in `docs/COSMIC-CHECKLIST.md`.

## Copy text

Copy text runs Tesseract on this machine; nothing leaves it. It needs the `tesseract-ocr` package,
which the Debian package recommends. Without it the button says which package to install and
everything else works. A large picture takes a few seconds; the window stays usable meanwhile, and
closing it stops the read.

## Planned

Screen recording is not in this version.

## Uninstall

```sh
cosmic-ext-astrograph keys remove
cosmic-ext-astrograph quit
sudo apt remove cosmic-ext-astrograph
```

`apt remove` keeps the autostart entry in `/etc/xdg/autostart`, which does nothing without the
program; `apt purge` removes it. Your pictures, settings and log stay where they are.

## Development

- `just test`: unit tests and the speed log parser's tests.
- `tools/check-deb-local.sh`: builds the .deb in an Ubuntu 24.04 container and installs and
  removes it on Ubuntu 24.04 and Debian 13 (needs Docker).
- `scripts/gen-third-party.py`: rewrites `THIRD-PARTY-LICENSES.md`.
- `tools/speed-gate.sh`: checks the time to the frozen selection and to a saved file at
  3440x1440 and 5120x2160 against the budgets in `docs/DESIGN.md`, in a nested compositor.
- `tools/overlay-check.sh`, `tools/service-check.sh`, `tools/toolbar-check.sh`,
  `tools/capture-check.sh`, `tools/thumb-check.sh`, `tools/editor-check.sh`: end-to-end tests in a
  nested compositor or virtual desktop.
- `tools/join-check.sh`: capture, click the thumbnail, redact, save, close and paste, with the
  service running, stopped and killed, with two editors, and with a deleted file.
- `docs/DESIGN.md` covers the design, `docs/PLAN.md` the work items, and
  `docs/COSMIC-CHECKLIST.md` the checks that need a real COSMIC session.

Licenses of the Rust crates Astrograph is built from are in `THIRD-PARTY-LICENSES.md`.

License: GPL-3.0-or-later.

COSMIC is a trademark of System76, Inc. Astrograph is an independent project and is not
affiliated with or endorsed by System76.
