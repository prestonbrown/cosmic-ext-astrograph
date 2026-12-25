# Astrograph design

Astrograph (`cosmic-ext-astrograph`) takes screenshots and screen recordings on the COSMIC™
desktop, and marks them up. It follows the flow of the macOS Screenshot app. The name is the
telescope built for taking photographs.

Status: release 1 (stills, thumbnail and editor) is built; recording is not. Risks 1, 2 and 4 were tested on one nested screen
with throwaway prototypes; the results are folded in below.

## Intent

COSMIC's screenshot tool saves a picture of a screen, window or region, and stops there.
Marking it up, hiding a password, pulling text out or recording a clip each needs another app.
On a Mac one key press starts all of it, and a thumbnail in the corner leads to the rest.

## Goals

1. **Fast to the crosshair.** Key press to a selectable screen within **100 ms** (p95).
2. **The Mac flow**: select, get a thumbnail, then ignore it, drag it or click it.
3. **Recording that doesn't disturb the desktop.** 60 fps at 3440×1440 using the GPU's
   encoder, with the budgets under Performance.
4. **Safe to share.** Hidden areas can't be recovered from the saved file.
5. **Looks like COSMIC**: libcosmic widgets, the user's theme, font and density.

## Non-goals

- A video editor. Trimming the ends is the limit.
- Uploading or share links. Nothing leaves the machine.
- Live streaming, webcam overlays, scheduled capture.
- HDR capture. cosmic-comp has no HDR support to capture from (source search, 2026-12-18).
- Desktops other than COSMIC.

## Compared with macOS

Release 1 is stills, release 2 is recording.

| macOS | Astrograph | Release |
|---|---|---|
| ⌘⇧3 whole screen | Toolbar; optional direct key | 1 |
| ⌘⇧4 region, Space for window | Super + Shift + S, same Space switch | 1 |
| ⌘⇧5 toolbar | The same key: the toolbar is always there | 1 |
| Hold Control to copy instead of saving | Same | 1 |
| Timer, save location, remember selection, show pointer | Same | 1 |
| Floating thumbnail: drag, click, dismiss | Same | 1 |
| Markup: shapes, arrow, text, highlight, crop, loupe | Same except loupe (later) | 1 |
| Signature, Instant Alpha, lasso | Not planned | – |
| Live Text | Copy text, read on this machine | 1 |
| Record screen, region, window | Same | 2 |
| Microphone, system audio, mouse clicks | Same | 2 |
| Trim from the thumbnail | Same | 2 |
| HDR format | Not planned | – |
| *(not in macOS Screenshot)* | Redact, numbered steps, pin to screen | 1 |
| *(not in macOS Screenshot)* | GIF export | 2 |

## Keys

| Key | Does |
|---|---|
| Super + Shift + S | Open region selection with the toolbar |
| Print Screen | The same |
| Shift + Print Screen | Take every screen at once, no selection |
| Alt + Print Screen | Take the focused window at once, no selection |
| Super + Shift + S while recording | Stop the recording |

- Super + Shift + S is free in COSMIC's default shortcuts.
- Print Screen runs COSMIC's `Screenshot` system action. Astrograph offers to point that action
  at itself on first run, says how to undo it, and restores the old value when turned off.
  Sextant does the same with the `Launcher` action. Any custom key bound to that action, such
  as an existing Alt + Shift + 4, follows along.
- Shift + Print Screen and Alt + Print Screen are bound by `keys install` when free, like Super + Shift + S:
  never over an occupied key without `--replace`, and `keys remove` restores what was there.
- **Mac-style keys** are bound by `keys install --mac`: Super + Shift + 3 (desktop), 4 (region),
  5 (toolbar). COSMIC uses those to move a window to workspace 3, 4 or 5.

While selecting:

| Key | Does |
|---|---|
| Drag, release | Take that region |
| Space | Switch between region and window |
| Hold Space while dragging | Move the region |
| Hold Shift / Alt while dragging | Lock one direction / resize from the center |
| Hold Ctrl on release or click | Copy only, save no file |
| Arrows, Shift + arrows | Nudge a drawn region by 1 / 10 px |
| Enter | Take the whole screen, or the region on show |
| ?, F1 | Show the list of keys; also the **Keys** button in Options |
| V | Switch between photo and video (release 2) |
| Esc | Cancel |

## Taking a still

1. The key press captures every screen at once, then shows each one **frozen** with the
   selection on top. Freezing keeps open menus, tooltips and video frames that would otherwise
   change or close. The capture finishes before the overlay takes the keyboard, because taking it closes
   open menus.
2. The screen dims slightly. The region being drawn is at full brightness, with its size in pixels
   beside the pointer. A small magnifier for exact edges is off by default: the Z key shows it for one selection,
   and the Options panel's "Show magnifier" switch (`show_magnifier` in `settings.ron`) shows it every time. Without it, the size takes its place by the pointer.
3. The toolbar sits at the bottom center of the screen with the pointer:
   **Screen · Window · Region | Options** (Photo and Video join it with recording). It hides during
   a drag and comes back if the drag is canceled.
4. Releasing the drag takes the picture. With "Remember last selection" on, the last region is
   already drawn, and Enter takes it.

**Options**: save to (Pictures/Screenshots, Desktop, Clipboard only, other folder), timer
(none, 5, 10 s), show pointer, remember last selection, show thumbnail, show magnifier, copy to clipboard,
shutter sound.

**Toolbar keys.** F6 moves the keyboard to the toolbar and back; O opens and closes Options. With the
focus on the toolbar, Tab, Shift+Tab and the arrows move, Enter and Space press. With Options open
the panel is modal, and Esc closes it before the next Esc cancels. Without the focus, Tab, the
arrows, Enter and Space keep their selection meaning (Tab still picks the window behind in window mode).

**Remember last selection** matches the screen by name and logical size. A screen that is gone or
changed size shows no region. **Other folder** ends the selection and opens the folder chooser. A switch in
Options sets the keys up or gives them back. **First run**: until answered, a notification when the service starts (its click opens a selection, since COSMIC draws no
buttons on it) and a line in the toolbar area when a selection opens ask whether to use Super+Shift+S and Print
Screen. Both share `keys_offer_answered`, so the offer is made once; "Not now" never asks again. After "Set up" the line
says "Keys set" with Undo and goes by itself; a taken key stays named until OK.

With a timer the frozen picture is dropped, the countdown shows on the live screen, and the
capture happens at zero. The shortcut again, or `cancel`, stops it. Esc does not: the countdown
takes no keyboard focus on purpose, because taking it would close the menu or popup the user is
setting up for the picture.

**Window mode** highlights the window under the pointer. It captures the window's own contents,
so anything covering it is left out. The shadow isn't included. On a scaled screen the picture has the screen's real
pixels; see "How it captures".

**Shutter sound** plays as soon as the picture exists, before it is encoded and saved; a cancel or a failed capture is
silent. It is the `screen-capture` sound of the installed freedesktop sound theme, played by `pw-play`, else `paplay`,
as a short-lived program, so the service holds no audio connection. On by default; `shutter_sound` in `settings.ron`.

**Region limits**: one region stays on one screen in release 1. Pictures are saved in the
screen's real pixels, whatever its scale.

**Files**: `Screenshot 2026-12-18 at 20.42.10.png`. No window titles or user names go in the
file or its metadata. Every still is also copied to the clipboard; a setting turns that off.

**At once.** `desktop` and `window --active` take the picture the moment the key is pressed, with no overlay
and no toolbar, as ⌘⇧3 does on a Mac. Each goes through the same file name, folder, clipboard, pointer setting and
thumbnail as the selection; the timer is not used. `--copy` copies without saving.

- `desktop` captures every screen together and arranges them as the screens are. The picture uses the largest scale
  of any screen; screens with a smaller scale are enlarged with a Catmull-Rom filter so sizes match what the user
  sees. Areas no screen covers are transparent (RGBA); a desktop with no gaps is saved as RGB. One screen gives the
  same picture as `screen`. If one screen fails, nothing is saved, since a picture missing a screen would pass for
  the whole desktop. The thumbnail goes on the screen with the focused window, else the screen that had it last.
- `window --active` takes the window the compositor reports as focused (the `activated` state of its toplevel
  info), its own contents with transparent corners. With no focused window nothing is saved and a notification says so.
- A request within 0.6 s of the previous desktop or window request is turned away, and each one turned away
  restarts that time. A key held down or pressed twice quickly makes one picture.
- Thumbnails are hidden for the capture, so no card is in the picture; a pin is.

## The thumbnail

Appears at the bottom right of the screen that was captured, for 5 seconds. The file is already
saved by then, so a crash or a missed click can't lose it.

- **Ignore it**: it slides away.
- **Hover**: it stays.
- **Buttons**: Copy, Copy text, Pin and Delete are icons in a column right of the picture, always there, so nothing
  moves or covers the picture. They are brighter on the card under the pointer, and the one under the pointer shows
  its name on its left.
- **Delete**: the file goes to the trash and a small "Deleted" with Undo takes the card's place for 5 seconds, level
  with the card's middle so that a second click on Delete cannot press it.
- **Drag it** into another app: drops the file.
- **Click it**: opens the editor.
- **Swipe or flick right**: dismisses it.

A second capture stacks above the first, up to three. A card never moves while the pointer is over the stack or a
button is held. Cards never take the keyboard, so Esc is not a card key. Cards are not in captures; a pin is, because
the user placed it and sees it there.

## The editor

An ordinary window: picture in the middle, tools along the top, style on the right. Below
700 px wide the style controls move into a popover.

| Tool | Key | Notes |
|---|---|---|
| Select | S | Move, resize, delete any mark |
| Arrow | A | |
| Line, rectangle, ellipse | L, R, E | Shift locks to straight, square, circle |
| Pen | P | Smoothed |
| Highlighter | H | |
| Text | T | |
| Step | N | Numbers itself 1, 2, 3; renumbers on delete |
| Redact | B | See below |
| Crop | C | |
| Copy text | G | Drag an area to copy its text. The toolbar's Copy text button and Ctrl + Shift + C read the whole picture |

Ctrl + Z / Ctrl + Shift + Z undo and redo, Ctrl + C copies the result, Ctrl + S saves,
Ctrl + Shift + S saves as, through the system's file chooser. Closing with unsaved marks asks once, naming the file
Save writes: Discard, Cancel, Save. The keyboard starts on Save. Results show as toasts; only failures stay.

**Redact** offers solid (default) and blocks. Blurred or pixelated text can be worked out from
its averages, so "blocks" draws a mosaic of random grays and uses nothing from underneath. Saving
writes flattened pixels, replaces the original file and the clipboard, and keeps no hidden copy;
the editor says so the first time. One gap: if the original was already copied, a clipboard
history (Sextant's included) still has it. The editor points that out when it applies.

**Copy text** runs Tesseract on this machine on the whole picture or a dragged area. Without
Tesseract the button explains which package to install.

**Pin** keeps the picture above other windows. Drag to move, scroll to resize, double-click to close. Esc closes it
after a click on it; the pin takes the keyboard only on a click.

The window has File, Edit and View menus. View ends with the list of keys (Ctrl+?) and About. The menus, the
keys and the list come from one table (`editor/keys`). Tab moves between buttons.

**Open** takes any image from disk, into a window of its own, so the editor is also the markup tool for Previewer
("Mark up" there opens the file here).

## Recording (release 2)

1. Choose Video. The frozen picture goes away; selection happens on the live screen.
2. A region stays on show with handles until Record or Enter is pressed. A window starts with a click.
3. A short 3-2-1 countdown (can be turned off), then recording starts.
4. Stop with Super + Shift + S, or the stop button. The thumbnail appears; clicking it opens trimming.

- **The stop button** is a small pill with the elapsed time. Captures of a screen include
  everything on it, our pill too, so for a region it sits outside the region, and for
  a full screen it goes on another screen. With one screen there is no pill: a red dot in the
  panel shows that recording is on, and clicking it stops. The dot appears in the video.
- **A red border** surrounds a recorded region, drawn outside the recorded pixels.
- **Sound**: microphone (pick one, or none) and system audio, each its own switch, both off at
  first. Both on are mixed to one track.
- **Pointer**: shown by default. Mouse-click rings are drawn by Astrograph if the pointer data
  allows it (see Risks).
- **Files**: MP4 with H.264 (H.265 as an option for wide screens) and AAC in Videos/Screen recordings. Written in fragments, so a
  crash or power cut loses seconds, not the recording.
- **GIF**: exported from a finished recording, with width, frame rate and the expected size shown
  before exporting.
- **Low disk**: recording stops and saves itself below 1 GB free, and says why.

## How it captures

What cosmic-comp offers, read from its source at `c907151` (2026-12-18):

| Need | Interface | Found |
|---|---|---|
| A screen | `ext-image-copy-capture` + output source | Shared memory and GPU buffers, 8- and 10-bit; all layers included |
| A window | Same, toplevel source | The window's contents even when covered or minimized, but always at one pixel per logical pixel; Faro uses this today |
| Pointer | Session option, or a separate pointer session | Both available |
| Window positions | `zcosmic-toplevel-info` `geometry` event | Position per screen, but **no stacking order** |
| Sandboxed apps | – | Capture is refused to Flatpak apps |

- **Stills** use shared memory: one copy, no GPU setup cost. Each still opens a new capture session, because an
  existing one answers only when the screen changes.
- **A window on a scaled screen** is captured together with its screen. The compositor refuses any other size for the
  window's own picture, so the real pixels exist only in the picture of the screen. The two are compared, one logical
  pixel at a time. Where the screen shows the same as the window, its real pixels are taken. The rest (covered, off the
  screen, see-through, under the mark of the focused window) is enlarged from the window's own picture with a
  Catmull-Rom filter. The scale is that of the screen showing most of the window.
- **The file is written while the picture goes to the clipboard**, and for `window --active` the clipboard connection
  is made during the capture. Both mostly wait.
- **Recordings** use GPU buffers that stay on the GPU, where they are converted to the encoder's format. Frames never
  pass through the CPU.
- **Two capture sessions take turns**, each with its own single buffer. One session got only every second frame when
  nested. Frames with equal timestamps are dropped, and each request waits 2 to 5 ms. If the live check shows that one
  session loses nothing on real screens, use one.
- cosmic-comp writes only the changed areas into a buffer, so rotating several buffers through one session leaves old
  content in the recording.
- cosmic-comp answers at every render. "No damage" means the screen didn't change; that answer's timestamp is
  wrong and is ignored.
- **Direct capture, not the screencast portal.** The portal shows its own picker every time,
  and the GStreamer PipeWire plugin isn't installed by default on the test machine. The portal is the
  fallback if a Flatpak is ever built.
- **Overlapping windows**: with no stacking order, the most recently used window under the pointer wins, which
  is right for the usual case. Clicking in the wrong place is possible, so Tab cycles through
  the windows under the pointer.

### Encoders

GStreamer, already used by Previewer. The first that works on the GPU showing the screen:

1. NVIDIA: `nvh264enc`, through OpenGL or CUDA memory.
2. AMD and Intel: `vah264enc`, GPU buffers directly.
3. Either of those fed from shared memory, if GPU buffers can't be imported.
4. Software: `openh264enc`, capped at 30 fps, with a note in Options that the GPU encoder isn't available.

The GPU encoders are in `plugins-bad` and `plugins-extra` on the test machine; the .deb would recommend them. A listed encoder may
still fail or be too slow, so each candidate is timed at the recording's size and the frame rate is capped to match. The
integrated AMD GPU on the test machine manages about 30 fps at 3440×1440, and 60 at 1600×900.

**H.264 stops at 4096 pixels wide** on both test GPUs, so a 5120×2160 screen can't be recorded in it at full size.
H.265 and AV1 on the NVIDIA card accepted that size in a test with a synthetic picture; speed wasn't settled. Wider recordings are scaled down to
4096 (see Decisions).

- The encoder starts during the countdown, because its first 0.2 s loses frames.
- Stopping repeats the last picture. Otherwise a recording of a still screen comes out too short.
- The input's color range is set explicitly (AMD shifts grays without it), and the H.264 High profile is requested.
- The screen's rotation is applied as a separate step from cropping.

## Structure

One program, one resident service, as in Sextant: a tiny client sends `region`, `screen`,
`window`, `stop` or `edit FILE` over a Unix socket. The service starts at login.

- `capture/`: Wayland sessions, buffers, pixel conversion. No UI.
- `select/`: the overlay. The selection logic (drag, Space, Shift, Alt, nudges, scale) is a pure state machine.
- `thumb/`, `pin/`: small layer surfaces.
- `editor/`: the mark list and undo are plain data; one renderer draws both the screen and the saved file.
- `record/`: the GStreamer pipeline, in **its own process**, so an encoder crash can't take down
  the service.

**The overlay is drawn without libcosmic.** The frozen picture is the overlay's own surface. The dimming, border
and size label are small subsurfaces, so moving the selection sends no picture data. It commits on every pointer
event; waiting for the frame callback doubles the delay of a drag.

libcosmic was measured too. It draws a full-screen interface buffer on every move, which took 33 ms at 5120×2160 and
120 Hz, against 16 ms without it. The editor, thumbnail and settings still use libcosmic.

- **The toolbar is drawn by us** too, as subsurfaces of the overlay. A libcosmic surface would bring a second event loop,
  a race for the keyboard, and much more memory than the 4 MB the service uses while idle, for a handful of buttons.
  It follows the COSMIC theme's colors, corner radii and text scale.
- Subsurfaces sit on whole logical pixels, so at scale 1.25 or 1.5 the drawn box can be off by part of a pixel. The
  saved crop uses the pointer position, not the drawn box.

### Shared code

- **Window capture**: start from Faro's `wayland_client/capture.rs`.
- **Custom shortcuts file**: Previewer's `quick_preview/shortcut.rs` already edits it safely and refuses taken
  keys. Sextant has its own code for system actions. Astrograph needs both and would be
  the third copy, so this is a small crate (see Decisions).

### With the rest of the family

- **Sextant**: commands for region, screen and record; recent captures as results.
- **Previewer**: "Mark up" on an image.
- **Clipboard history**: captures land in Sextant's history like any copied image.

## Performance

Budgets, each checked by a script:

| What | Budget |
|---|---|
| Key press → frozen screen with selection, p95 | 100 ms |
| Pointer event → our commit, p95 | 2 ms, shown on the compositor's next possible frame |
| Release → file saved and thumbnail shown, 3440×1440, p95 | 400 ms |
| Service idle memory / CPU | 50 MB / 0% |
| Recording 3440×1440 at 60 fps, GPU encoder: CPU | under 25% of one core |
| Same: late or dropped frames | under 0.5% |
| Recorder process memory, NVIDIA | 500 MB |
| Same: sound and picture apart after 10 minutes | under 40 ms |

Test sizes: 5120×2160 at 120 Hz, scale 1.25, and 3440×1440 at 60 Hz.

Measured for the overlay, p95. The last two rows are a nested compositor with one screen. "Drawn" means the compositor has drawn the
frame, not that the monitor shows it.

| | Open | Pointer event → drawn |
|---|---|---|
| **Real desktop, both screens at once** (31 opens, 153 moves) | **41 ms**, slowest 42 | **16 ms**, slowest 18 |
| 5120×2160, 120 Hz | 52 ms | 16 ms |
| 3440×1440, 60 Hz | 63 ms | 32 ms, all of it the compositor |

Measured for recording, 60 s runs of full-screen moving content in the same kind of nested compositor. "Missing" leaves
out the first second.

| | Missing frames | CPU, one core | Memory |
|---|---|---|---|
| NVIDIA, 3440×1440 at 60 fps | 0 | 8% | 451 MB |
| AMD integrated, 1600×900 at 60 fps | 0 | 1.4% | 90 MB |
| Shared memory into the NVIDIA encoder | 0 | 20% | 640 MB |
| Software, 3440×1440 at 60 fps | 0 | 121% | 194 MB |

On the real 3440×1440 screen, a program drawing 30 pictures a second like a video player kept its full rate in three 8 s
recordings, and its longest wait stayed at 21 ms. One session caught 238 or 239 of about 240 pictures. Two sessions returned
475, about twice as many as were drawn, so dropping repeats by equal timestamps isn't enough on real screens. Whether one
session keeps up with 60 pictures a second there is not yet measured.

The other budgets are still targets.

## Privacy

- Captures stay on this machine. No network code at all.
- Logs hold sizes, timings and errors; never file contents, recognized text or window titles.
- Frozen screens live in memory and are dropped when selection ends.
- A recording is always visible somewhere: the pill, or with one screen the panel's red dot.
  If neither can be shown, recording doesn't start.

## Packaging

- **.deb first.** GPLv3.
- **Flatpak isn't practical.** cosmic-comp refuses both capture and layer surfaces to sandboxed
  apps. Only the editor would work there.

## Testing

- **Unit**: the selection state machine, scale and pixel math, mark list and undo, step
  renumbering, file naming. Expected values are written by hand.
- **Redaction**: two pictures that differ only under the redacted area must save byte-identical
  pixels there.
- **Capture**: draw a known test pattern in a nested cosmic-comp and compare the saved pixels exactly, at scale
  1, 1.5 and 2.
- **Memory**: 30 opens must not grow our process or cosmic-comp. A `wl_buffer` left undestroyed leaks a whole picture
  per open in the compositor.
- **Recording**: a pattern with a frame counter and a beep; read back the counter and
  the offset between them.
- All of it runs in a virtual desktop, never the live one. GPU recording and several screens
  can't be shown there, so they are checked by hand in a real session.

## Risks, in the order to prove them

1. **GPU recording path: done on one nested screen**, on NVIDIA and AMD. Still to check: real screens, anything at 5120×2160, 10-minute runs,
   sound, recording a single window, and whether a buffer can be reused before the GPU has finished reading it.
2. **The frozen overlay within 100 ms: done**, drawn without libcosmic, on the real desktop with both screens. Early nested
   runs had 4 opens of about 150 that took 0.8 to 1.5 s. 589 later nested ones and 31 real ones had none, and the
   cause wasn't found.
3. **Dragging the thumbnail out of a layer surface** into Files, a browser and a chat app.
4. **Open menus in the picture: done** for GTK 3, GTK 4 and COSMIC Files. Panel applets, browsers and XWayland apps
   weren't tried.
5. **Pointer clicks while recording.** Wayland doesn't tell an app about clicks in other windows. The
   click rings may not be possible, and then they are dropped.
6. **Selected text quality** from Tesseract on small interface text; scaling up first should help.

## Milestones

Each ends in something usable.

| | Contents |
|---|---|
| **M0: proof** | Risks 1 and 2 as throwaway programs, with numbers. Go or change the plan |
| **M1: take** | Region, window, screen; toolbar and options; save and copy; the keys |
| **M2: thumbnail** | Thumbnail, drag out, pin |
| **M3: editor** | All tools, redact, copy text. **Release 1** |
| **M4: record** | Screen, region, window; sound; stop; crash-safe files |
| **M5: finish clips** | Trim, GIF. **Release 2** |

## Decisions

Made by the author on 2026-12-18.

1. Releasing the drag takes the picture at once. A video region leaves the box to adjust.
2. Every still is saved and also copied to the clipboard. Clipboard history then keeps the unredacted picture.
3. Files go to `Pictures/Screenshots`.
4. One app for photo and video, with recording as release 2.
5. A recording wider than 4096 pixels is scaled down to 4096 and stays H.264. Options offers full size in H.265.

The shared shortcuts code starts as `crates/cosmic-shortcuts` in this repository. Whether it becomes its own public crate,
with Previewer and Sextant using it, is decided later.

## Sources

- Apple: [Take screenshots or screen recordings on Mac](https://support.apple.com/guide/mac-help/mh26782/mac),
  [Take a screenshot on Mac](https://support.apple.com/en-ie/102646),
  [How to record the screen on Mac](https://support.apple.com/en-sg/HT208721),
  [Mark up files on Mac](https://support.apple.com/guide/mac-help/mchl1fd88863/mac)
- [cosmic-comp](https://github.com/pop-os/cosmic-comp) `c907151`: `src/wayland/handlers/image_copy_capture/`, `src/state.rs`
- [xdg-desktop-portal-cosmic](https://github.com/pop-os/xdg-desktop-portal-cosmic): `src/screenshot.rs`, `src/screencast.rs`
