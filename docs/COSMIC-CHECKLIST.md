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
12. Take a picture and leave it alone: a thumbnail appears at the bottom right of the screen that was captured, and
    slides away after 5 seconds. With two screens, it is on the screen of the capture.
13. Type in another window, then hover the thumbnail and keep typing, with Esc among the keys: all keys reach that
    window and the card stays until it times out or is swiped away.
14. Take three pictures quickly: three cards stack, newest on top. A fourth removes the oldest.
15. Drag a card into a chat window, a file manager and a mail compose window: each gets the file. Dragging from the
    card to the right and slightly up is a drag, not a swipe; a quick flick to the right dismisses the card.
16. Delete a file on the Pictures folder: it appears in the trash of the file manager and can be restored.
17. Pin a picture, then open another window: the pin stays above it. Drag moves it, the wheel resizes it, Esc
    after a click on it and a double click close it. Moving the pointer over it takes no keys from the other window;
    a new capture still shows it. With two screens, unplug the one it is on: it appears on the other. Pin on a screen with scale 1.5: the pin is as sharp as
    the thumbnail.
18. Start a region selection while a thumbnail is showing: the selection opens as fast as without it and the saved
    picture does not contain the thumbnail.
19. Two screens of different scales: Shift+Print Screen saves one picture with both, arranged as in Settings. The
    smaller-scale screen is enlarged, not shrunk. Holding the key down saves one file. A thumbnail shows on the
    screen of the focused window and is not in the picture.
20. Alt+Print Screen with a window focused saves that window, with rounded corners transparent, even when another
    window covers it. With nothing focused (click the desktop background) nothing is saved and a notification says so.
21. Shift+Print Screen and Alt+Print Screen keep working after `keys install` on a session where they were bound
    before: the report names them as taken, and `keys remove` gives them back unchanged.
22. The keys offer, on a session where the keys are not set up (`cosmic-ext-astrograph keys status` shows nothing
    bound) and `keys_offer_answered` is not in settings.ron: ten seconds after the service starts a notification asks
    "Use Super+Shift+S and Print Screen for screenshots?". Click it: a selection opens with the Set up / Not now line,
    and nothing is installed (`keys status` still shows nothing). Answer Set up there: the notification is gone.
    Start again from a fresh state and close the notification with its X: the offer is never made again, in the
    notification or in a selection. Let it expire instead: it is asked again at the next service start, and after the
    third start that posted it, no more notifications (the selection line still asks).
23. In the markup window, File, Open shows the desktop's file chooser; the chosen picture opens in a second window.
    Open a menu and close it by clicking elsewhere: the window stays.
