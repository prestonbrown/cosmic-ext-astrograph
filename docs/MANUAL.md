# Astrograph manual

Astrograph takes screenshots on the COSMIC desktop and marks them up. For installing and for what it stores,
see the [README](../README.md).

## Contents

- [Setting up the keys](#setting-up-the-keys)
- [Taking a picture](#taking-a-picture)
- [Options](#options)
- [The thumbnail](#the-thumbnail)
- [Marking up a picture](#marking-up-a-picture)
- [Hiding private details](#hiding-private-details)
- [Copying text from a picture](#copying-text-from-a-picture)
- [Keyboard reference](#keyboard-reference)
- [Command line](#command-line)
- [Troubleshooting](#troubleshooting)

## Setting up the keys

The first time the service starts, a notification asks whether to use Super+Shift+S and Print Screen. Click
it: a selection opens with **Set up** and **Not now** above the toolbar. Closing the notification counts as Not
now. After **Set up**, **Undo** takes the keys back. The switch **Super+Shift+S and Print Screen** under
[Options](#options) does the same at any time.

From a terminal:

```sh
cosmic-ext-astrograph keys install
```

A key that is already bound is left alone. Add `--replace` to take it anyway. Add `--mac` to also bind
Super+Shift+3 (all screens), 4 and 5 (selection); COSMIC uses those to move a window to a workspace.

`cosmic-ext-astrograph keys status` shows what is bound. `cosmic-ext-astrograph keys remove` puts back what
was there before. An entry you changed yourself since is left as you set it.

## Taking a picture

Press Super+Shift+S or Print Screen. The screen freezes, dims, and shows a toolbar:
**Screen**, **Window**, **Region**, **Options**. Esc cancels, and so does pressing the key again.

**A region.** Drag a rectangle and let go. The size in pixels shows beside the pointer. Hold Space while
dragging to move the rectangle, Shift to lock one direction, Alt to size it from the center. Press Z for a
magnifier.

**A window.** Press Space or click **Window**, then click the window. The picture is the window's own
contents, so anything covering it is left out, and its shadow is not included. Tab picks the next window under
the pointer.

![Window mode: the window under the pointer stays bright, with its size](images/window.png)

**A screen.** Click **Screen**, or press Enter with no region drawn.

**Without the selection.** Shift+Print Screen takes all screens in one picture, arranged as they are. Alt+Print
Screen takes the focused window.

**Copy without saving.** Hold Ctrl when you let go or click.

**With a timer.** Choose 5 s or 10 s under Options, then select. A countdown shows on the live screen and the
picture is taken at zero. Press the shortcut again to stop it.

Files are named like `Screenshot 2026-12-18 at 20.42.10.png`. Pictures are saved at the screen's real pixels.
On a scaled screen, the parts of a window that another window covers or that are off the screen are a little softer.

## Options

Click **Options** or press O.

![The Options panel](images/options.png)

- **Save to**: Pictures/Screenshots, Desktop, Clipboard only, or another folder.
- **Timer**: none, 5 s or 10 s.
- **Show pointer**: include the pointer in the picture.
- **Remember last selection**: draw the last region again, so Enter takes it.
- **Show thumbnail**: show the corner thumbnail after saving.
- **Show magnifier**: show the magnifier in every selection.
- **Copy to clipboard**: also copy each saved picture.
- **Shutter sound**: play a camera sound when a picture is taken.
- **Super+Shift+S and Print Screen**: whether these keys open Astrograph.

**Keys** at the top of the panel, or `?`, lists the keys.

![The list of keys over the selection](images/keys.png)

## The thumbnail

After a picture is saved, its thumbnail appears at the bottom right of that screen for 5 seconds.

![The thumbnail: the picture, and the buttons Copy, Copy text, Pin and Delete beside it](images/thumbnail.png)

- The buttons beside the picture are **Copy**, **Copy text**, **Pin** and **Delete**. Each shows its name under the
  pointer.
- Put the pointer on the thumbnail to keep it.
- Click the picture to mark it up.
- Drag it into another app to drop the file there.
- Swipe it to the right to dismiss it.

Up to three stack. **Delete** moves the file to the trash. **Undo**, shown in the thumbnail's place for a few seconds,
brings it back.

**Pin** keeps the picture above other windows. Drag it to move it, scroll to resize it. Double-click it, or
click it and press Esc, to close it.

![A pinned map above a packing list](images/pin.png)

## Marking up a picture

Click a thumbnail, choose **Open With, Astrograph Markup** on a picture file, or run
`cosmic-ext-astrograph edit FILE`. It opens PNG, JPEG, WebP and GIF. **File, Open** opens another picture in a
window of its own.

![The markup window: a map with numbered steps, a text with an arrow, a highlighted line and two redactions](images/editor.png)

- Pick a tool in the toolbar or press its letter, then drag on the picture.
- Color, thickness and text size are on the right. In a narrow window they are under **Style**.
- **Select** (S) moves, resizes and deletes marks.
- **Text** (T): click and type. Esc finishes. Double-click text to edit it again.
- **Step** (N): each click adds the next number. Deleting one renumbers the rest.
- **Crop** (C): drag the area to keep.
- Scroll to zoom. Drag with the middle button to move around.
- The **View** menu has the zoom commands, the list of keys, and About with the version and links.

**Save** (Ctrl+S) writes the marks into the file and copies the result. A WebP or GIF file, or an animated or
16-bit PNG, is saved as a new PNG beside the original. **Save as** (Ctrl+Shift+S) opens the file chooser to write
another file, PNG or JPEG. **Copy** (Ctrl+C) copies the result without saving. Closing with unsaved marks asks
whether to Save, Discard or Cancel, and says which file Save writes.

## Hiding private details

Use **Redact** (B) and drag over what to hide.

- **Solid** paints a flat block.
- **Blocks** paints random gray squares that use nothing from the picture.

Saving replaces the pixels in the file; nothing under the block is kept. Two places can still hold the old
picture: a clipboard history, if the picture was copied before you redacted it, and any other copy of the file.

## Copying text from a picture

This needs the `tesseract-ocr` package.

- **Copy text** on a thumbnail, or Ctrl+Shift+C in the markup window, copies the text in the whole picture.
- The **Copy text** tool (G) copies the text in an area you drag.

Text under a redaction is not read. Reading happens on your machine. A large picture takes a few seconds.

## Keyboard reference

### While selecting

| Key | Does |
|---|---|
| Space | Switch between region and window |
| Space while dragging | Move the region |
| Shift, Alt while dragging | Lock a direction, size from the center |
| Ctrl on release or click | Copy only, save no file |
| Arrows, Shift+arrows | Nudge a drawn region by 1 or 10 pixels |
| Enter | Take the whole screen, or the drawn region |
| Tab | In window mode, the next window under the pointer |
| O | Options |
| F6 | Move the keyboard to the toolbar and back |
| Z | Magnifier |
| ?, F1 | List of keys |
| Esc | Close the panel, then cancel |

With the keyboard on the toolbar, Tab, Shift+Tab and the arrows move, and Enter or Space presses.

### In the markup window

| Key | Does |
|---|---|
| Ctrl+O | Open another picture |
| Ctrl+S, Ctrl+Shift+S | Save, Save as |
| Ctrl+W, Ctrl+Q | Close |
| Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y | Undo, redo |
| Ctrl+C, Ctrl+Shift+C | Copy the picture, copy its text |
| Delete, Esc | Delete the selected mark, deselect |
| Ctrl+0, Ctrl++, Ctrl+- | Fit, zoom in, zoom out |
| Ctrl+?, F1 | List of keys |
| Tab, Shift+Tab, Enter | Move between buttons, press one |
| S A L R E | Select, arrow, line, rectangle, ellipse |
| P H T N B C G | Pen, highlighter, text, step, redact, crop, copy text |

While typing text: Esc or Ctrl+Enter finishes, Enter starts a new line, Ctrl+Z drops the typing,
Ctrl+A selects all and Ctrl+V pastes. Tab does nothing until you finish.

## Command line

```
cosmic-ext-astrograph region            open the selection; again to close it
cosmic-ext-astrograph window            open it in window mode
cosmic-ext-astrograph screen [NAME]     take a whole screen
cosmic-ext-astrograph desktop [--copy]  all screens in one picture
cosmic-ext-astrograph window --active [--copy]   the focused window
cosmic-ext-astrograph edit FILE         mark up a picture
cosmic-ext-astrograph cancel | status | quit
cosmic-ext-astrograph serve             run the service
cosmic-ext-astrograph keys install [--replace] [--mac] | remove | status
```

`--copy` copies to the clipboard and saves no file. Commands that take a picture start the service when none
is running.

## Troubleshooting

**The key does nothing.** Run `cosmic-ext-astrograph keys status`. If a key is bound to something else, run
`keys install --replace`, or pick a key in COSMIC Settings with the command `cosmic-ext-astrograph region`.

**"The compositor refused to share the screen."** Run Astrograph outside a sandbox.

**"Could not save the screenshot."** The notification says why. The picture is on the clipboard. Free disk
space, or pick another folder under Options.

**Copy text says it needs Tesseract.** Install `tesseract-ocr` (and `tesseract-ocr-eng` if it asks for the
English data).

**The file or folder chooser does not open.** Install `xdg-desktop-portal-cosmic`, then log out and in.

**Something else.** The log is in `~/.local/state/cosmic-ext-astrograph/`. `cosmic-ext-astrograph quit` stops
the service; the next command that takes a picture starts it again.
