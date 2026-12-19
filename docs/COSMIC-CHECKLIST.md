# Checks for a real COSMIC session

The nested compositor used by the test scripts has one screen, one scale and no panel. These
checks need a real session. Each line says what to do and what should happen.

1. Two screens with different scales (for example 1 and 1.5): press Super+Shift+S. Both screens
   freeze and dim at once; drag a region on each; the saved PNG has the screen's real pixel size
   and matches what was selected.
2. Unplug one of two screens during a selection. The selection closes or continues on the
   remaining screen, the service stays alive (`cosmic-ext-astrograph status` prints `idle`), and
   the next key press works.
3. After `keys install`, Super+Shift+S opens the selection. A key that is already bound is reported
   as taken and left alone.
4. Press Print Screen after `keys install`: it opens the Astrograph selection, not COSMIC's.
   After `keys remove` it does what it did before. With the program removed instead (rename the
   binary), Print Screen opens COSMIC's own screenshot, or your earlier command.
5. Options, Other folder: the selection closes, the folder chooser opens in front, and a picture
   taken after pressing the key again lands in the chosen folder.
6. HDR or night light on: the frozen picture and the saved file have the same colors as the
   screen looks without the filter, or the difference is noted.
7. F6 moves the keyboard to the toolbar and back; Tab and the arrows move between buttons, Enter
   and Space press; with Options open Esc closes the panel first and the next Esc cancels.
8. Tab in window mode with overlapping windows picks the next window under the pointer, and the
   saved picture is that window's own contents.
9. A menu or tooltip open in another app before the key press is in the frozen picture.
10. Log out and in: the service is running again without a manual start (`cosmic-ext-astrograph status`).
11. Ctrl held on release saves no file and the clipboard holds the picture; pasting into another
    app inserts it.
