# Astrograph

Astrograph takes screenshots on the COSMIC desktop and marks them up. You select a region, a window or a
screen; it saves a PNG, copies it to the clipboard and shows a thumbnail you can click to draw on.

![A region selected over a frozen screen, with the toolbar below it](docs/images/region.png)

The [manual](docs/MANUAL.md) explains each task.

## What it does

- Takes a region, a window, one screen or all screens together, with an optional 5 or 10 second timer.
- Freezes the screen while you select, so open menus stay in the picture.
- Saves to Pictures/Screenshots, the Desktop, another folder or the clipboard only.
- Shows a thumbnail to copy, drag into another app, pin above other windows or delete.
- Marks up a picture: arrows, lines, boxes, pen, highlighter, text, numbered steps, redaction, crop.
- Copies the text in a picture, read on your machine with Tesseract.

It does not record the screen.

## Install

Download `cosmic-ext-astrograph_0.1.0_amd64.deb` from the
[releases page](https://github.com/prestonbrown/cosmic-ext-astrograph/releases) and install it:

```sh
sudo apt install ./cosmic-ext-astrograph_0.1.0_amd64.deb
```

The release page also has `SHA256SUMS`. The service starts with your next COSMIC session. To use it now, run
`cosmic-ext-astrograph region`. For Copy text, install `tesseract-ocr` (the package recommends it).

To remove it, give the keys back first:

```sh
cosmic-ext-astrograph keys remove
cosmic-ext-astrograph quit
sudo apt remove cosmic-ext-astrograph
```

## Keys

On first run a notification offers to set up the keys. You can also run
`cosmic-ext-astrograph keys install`; `keys remove` puts back what was there.

| Key | Does |
|---|---|
| Super + Shift + S, or Print Screen | Open the selection |
| Shift + Print Screen | Take all screens at once |
| Alt + Print Screen | Take the focused window at once |

While selecting, press `?` or F1 for the list of keys. In the markup window, press Ctrl+? or F1.
Both lists are in the [manual](docs/MANUAL.md#keyboard-reference).

## Where data is stored

| Where | What |
|---|---|
| `~/Pictures/Screenshots/` | Saved pictures (your Pictures folder) |
| `~/.config/cosmic-ext-astrograph/settings.ron` | Options, the last region, whether the key offer was answered |
| `~/.local/state/cosmic-ext-astrograph/` | The service log and the record `keys remove` reads |
| `$XDG_RUNTIME_DIR/cosmic-ext-astrograph.sock` | The service's socket |

The log holds timings and errors. It does not hold window titles, picture contents or recognized text.
`keys install` also edits COSMIC's shortcut files in `~/.config/cosmic/`.

## What it connects to

Nothing on the network. It talks to the Wayland compositor, to its own service over the socket above, and to
the session D-Bus for notifications and the desktop's file and folder chooser.

## Known limits

- COSMIC only. There is no Flatpak, because cosmic-comp does not let sandboxed apps capture the screen.
- A region stays on one screen.
- No screen recording and no HDR capture.
- Picking **Other folder** closes the selection; press the key again afterward.
- A clipboard history keeps every picture that goes to the clipboard, including one you redact later.
- Without the service running, a picture copied in the markup window lasts only while the window is open.

## Building

You need a Rust toolchain that supports edition 2024, `just`, `pkg-config`, `libxkbcommon-dev` and
`libwayland-dev`.

```sh
git clone https://github.com/prestonbrown/cosmic-ext-astrograph
cd cosmic-ext-astrograph
just package                       # builds ../cosmic-ext-astrograph_<version>_amd64.deb
```

`just build-release` builds both programs in `target/release/`, and `just install` copies the files under
`/usr`. `just test` runs the unit tests. The `tools/*-check.sh` scripts run end-to-end tests in a nested
compositor or a virtual desktop. `tools/readme-shots.sh OUTDIR` retakes the pictures.

The design is in [docs/DESIGN.md](docs/DESIGN.md), and checks that need a real session are in
[docs/COSMIC-CHECKLIST.md](docs/COSMIC-CHECKLIST.md).

## License

GPL-3.0-or-later. Licenses of the Rust crates it is built from are in `THIRD-PARTY-LICENSES.md`.

COSMIC is a trademark of System76, Inc. Astrograph is an independent project and is not affiliated with or
endorsed by System76.
