"""The thumbnail and the editor together, driven in a nested cosmic-comp: capture, click the card, redact, save, close,
paste. Started by tools/join-check.sh, which sets up the compositor.

usage: join-check.py NEST_DIR ROOT SHOTDIR [scenario ...]
Scenarios: card, stopped, killed, two, gone. Every check prints ok or FAIL; the exit code is 1 after any FAIL.
All pictures are of a made-up notes window (tools/demo-window.py).
"""
import os
import re
import socket
import subprocess
import sys
import time

V, ROOT, SHOTS = sys.argv[1], sys.argv[2], sys.argv[3]
SCENARIOS = sys.argv[4:] or ["card", "stopped", "killed", "two", "gone"]
NEST = os.path.join(ROOT, "tools", "nest.sh")
BIN = os.path.join(ROOT, "target", "release", "cosmic-ext-astrograph")
EDITOR = os.path.join(ROOT, "target", "release", "cosmic-ext-astrograph-editor")
PROBE = os.path.join(ROOT, "target", "release", "examples", "png_probe")
for var in ("WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS"):
    os.environ.pop(var, None)
WRAPPER = os.path.join(V, "editor-wrapper.sh")
STARTS = os.path.join(V, "editor-starts")
# Clients never start a service of their own, so a stopped service stays stopped.
os.environ["EXTRA"] = f"ASTROGRAPH_NO_START=1 ASTROGRAPH_EDITOR_PROGRAM={WRAPPER}"
SHOTS_DIR = os.path.join(V, "home", "Pictures", "Screenshots")
SERVICE_LOG = os.path.join(V, "state", "cosmic-ext-astrograph", "log")
W, H = 1920, 1080
# The first card of a screen: its picture part, in output pixels.
CARD_PICTURE = (W - 252 + 16 + 110, H - 466 + 310 + 30)
# The fill of the Discard button of the close prompt, which no other part of the editor has, and how far its Save
# button is to the right.
DISCARD_COLOR = (255, 160, 154)
SAVE_FROM_DISCARD = 450
# The part of the capture that holds text of the notes window, in picture pixels.
REDACT = ((760, 330), (1160, 470))

failures = []


def check(ok, what):
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    if not ok:
        failures.append(what)


def nest(*cmd, timeout=60, **kw):
    return subprocess.run([NEST, *cmd], capture_output=True, timeout=timeout, **kw)


def run_in(*cmd, timeout=60):
    return nest("in", *cmd, timeout=timeout)


def probe(*args):
    r = subprocess.run([PROBE, *map(str, args)], capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stderr
    return r.stdout.split()


def send(*lines, settle=0.0):
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(10)
    s.connect(os.path.join(V, "vinput.sock"))
    f = s.makefile("rw")
    for line in lines:
        f.write(line + "\n")
        f.flush()
        ans = f.readline().strip()
        assert ans == "done", (line, ans)
    s.close()
    time.sleep(settle)


def log_text():
    try:
        return open(SERVICE_LOG, errors="replace").read()
    except OSError:
        return ""


def wait_for(what, ok, timeout=15):
    end = time.time() + timeout
    while time.time() < end:
        if ok():
            return True
        time.sleep(0.1)
    print(f"     timed out waiting for {what}", flush=True)
    return False


def paste():
    r = run_in("timeout", "5", "wl-paste", "--no-newline", "--type", "image/png")
    return r.stdout if r.returncode == 0 and r.stdout else None


def read(path):
    with open(path, "rb") as f:
        return f.read()


def shot(name):
    nest("shot", os.path.join(SHOTS, name))


def setup():
    os.makedirs(SHOTS_DIR, exist_ok=True)
    cfg = os.path.join(V, "cfg")
    mode = os.path.join(cfg, "cosmic", "com.system76.CosmicTheme.Mode", "v1")
    os.makedirs(mode, exist_ok=True)
    open(os.path.join(mode, "is_dark"), "w").write("true")
    os.makedirs(os.path.join(cfg, "cosmic-ext-astrograph"), exist_ok=True)
    with open(os.path.join(cfg, "cosmic-ext-astrograph", "settings.ron"), "w") as f:
        f.write("(keys_offer_answered: true)")
    # An editor that keeps its own log, so its trace of the pointer can be read.
    with open(WRAPPER, "w") as f:
        f.write(f"#!/bin/sh\necho \"$$ $2\" >> '{STARTS}'\n"
                f"ASTROGRAPH_EDITOR_TRACE=1 exec '{EDITOR}' \"$2\" 2>> '{V}/editor-'$$'.log'\n")
    os.chmod(WRAPPER, 0o755)
    open(STARTS, "w").close()
    # A smaller notes window for the README pictures sits whole on the screen, in the middle.
    size = ["env", "DEMO_WIDTH=820", "DEMO_HEIGHT=540"] if SCENARIOS == ["shots"] else []
    nest("bg", "notes", *size, "python3", "-I", os.path.join(ROOT, "tools", "demo-window.py"))
    time.sleep(3)


def start_service():
    nest("bg", "svc", BIN, "serve")
    ok = wait_for("the service", lambda: run_in(BIN, "status").returncode == 0, 20)
    assert ok, "the service did not start"
    return int(open(os.path.join(V, "svc.pid")).read())


def stop_service(kill=False):
    pid = int(open(os.path.join(V, "svc.pid")).read())
    if kill:
        os.kill(pid, 9)
        wait_for("the service to die", lambda: not alive(pid), 5)
    else:
        run_in(BIN, "quit")
        wait_for("the service to stop", lambda: not alive(pid), 10)


def alive(pid):
    try:
        with open(f"/proc/{pid}/stat") as f:
            return f.read().rsplit(")", 1)[1].split()[0] != "Z"
    except OSError:
        return False


def capture():
    """Takes the whole screen. Returns the saved file."""
    before = log_text().count("card ready")
    r = run_in(BIN, "screen")
    assert r.returncode == 0, r.stderr
    path = max((os.path.join(SHOTS_DIR, n) for n in os.listdir(SHOTS_DIR) if n.endswith(".png")),
               key=os.path.getmtime)
    wait_for("the card", lambda: log_text().count("card ready") > before)
    return path


def click_card():
    x, y = CARD_PICTURE
    send(f"move {x - 3} {y - 3}", f"move {x} {y}", "wait 0.4", "down", "wait 0.05", "up")


class Editor:
    """An editor window that a card (or the check itself) started."""

    def __init__(self, known):
        ok = wait_for("the editor to start", lambda: len(open(STARTS).read().split("\n")) > known + 1, 20)
        assert ok, "no editor started\n" + log_text()[-1500:]
        pid, self.file = open(STARTS).read().strip().split("\n")[known].split(" ", 1)
        self.pid = int(pid)
        self.log_path = os.path.join(V, f"editor-{pid}.log")
        self.mark = 0
        assert wait_for("the picture to open", lambda: "opened" in self.log() or "open failed" in self.log(), 30)
        assert wait_for("the first frame", lambda: "Resized" in self.log(), 30)
        time.sleep(1.0)

    def log(self):
        try:
            with open(self.log_path, errors="replace") as f:
                f.seek(self.mark)
                return f.read()
        except OSError:
            return ""

    def running(self):
        return alive(self.pid)

    def calibrate(self):
        """Finds where the picture area is, from the pointer positions the editor traces."""
        everything = open(self.log_path, errors="replace").read()
        sizes = re.findall(r"Resized\(Size \{ width: ([\d.]+), height: ([\d.]+) \}\)", everything)
        self.surface = (float(sizes[-1][0]), float(sizes[-1][1]))
        self.mark = os.path.getsize(self.log_path)
        send("move 900 500", "move 910 520")
        assert wait_for("the pointer trace", lambda: "Move(" in self.log(), 20)
        time.sleep(0.3)
        m = re.findall(r"Move\(Point \{ x: ([\d.]+), y: ([\d.]+) \}\)", self.log())
        self.origin = (910 - float(m[-1][0]), 520 - float(m[-1][1]))

    def to_screen(self, p, pic):
        sw, sh = self.surface
        s = min((sw - 48) / pic[0], (sh - 48) / pic[1], 1.0)
        return (self.origin[0] + sw / 2 + (p[0] - pic[0] / 2) * s, self.origin[1] + sh / 2 + (p[1] - pic[1] / 2) * s)

    def redact(self, a, b, pic=(W, H)):
        # A banner above the picture moves it, so look again.
        self.calibrate()
        (ax, ay), (bx, by) = self.to_screen(a, pic), self.to_screen(b, pic)
        cmds = ["key b", f"move {ax:.0f} {ay:.0f}", "down"]
        cmds += [f"move {ax + (bx - ax) * i / 4:.0f} {ay + (by - ay) * i / 4:.0f}" for i in range(1, 5)]
        send(*cmds, "up", settle=0.3)

    def save(self):
        n = self.log().count("saved ")
        send("chord ctrl+s")
        return wait_for("the save", lambda: self.log().count("saved ") > n, 20)

    def close_with_save(self):
        send("chord ctrl+q", settle=0.8)
        # The prompt sits in the middle of the window, wherever that is: the Discard button is found by its color on a
        # screenshot and the Save button is to its right.
        path = os.path.join(SHOTS, "close-prompt.png")
        nest("shot", path)
        found = probe("find", path, *DISCARD_COLOR, 8, 0, 0, W, H)
        if found[0] != "at":
            print("     the Discard button was not found on the screen", flush=True)
            return False
        x, y = int(found[1]) + SAVE_FROM_DISCARD, int(found[2])
        send(f"move {x} {y}", "wait 0.2", "down", "wait 0.05", "up")
        return wait_for("the editor to close", lambda: not self.running(), 20)


def keep_copy(path, name):
    copy = os.path.join(V, name)
    with open(copy, "wb") as f:
        f.write(read(path))
    return copy


def editors_started():
    return len(open(STARTS).read().strip().split("\n")) if open(STARTS).read().strip() else 0


def redacted_ok(original, saved, what, box=REDACT):
    """The saved file differs from the original only inside the redaction, in one color."""
    out = probe("diff", original, saved)
    differs, bbox, colors = int(out[1]), tuple(int(v) for v in out[3:7]), int(out[8])
    (ax, ay), (bx, by) = box
    inside = bbox[0] >= ax - 6 and bbox[1] >= ay - 6 and bbox[2] <= bx + 6 and bbox[3] <= by + 6
    big = bbox[2] - bbox[0] > (bx - ax) * 0.8 and bbox[3] - bbox[1] > (by - ay) * 0.8
    check(differs > 0 and inside and big and colors == 1, f"{what}: the redaction is in the file, one color, inside the box {out}")


def scenario_card():
    print("== card: capture, click the card, redact, save, close, paste", flush=True)
    start_service()
    original = capture()
    original_bytes = read(original)
    kept = keep_copy(original, "card-original.png")
    check(paste() == original_bytes, "the capture is on the clipboard")
    check(int(probe("content", original, *REDACT[0], REDACT[1][0] - REDACT[0][0], REDACT[1][1] - REDACT[0][1])[1]) > 8,
          "the part to redact holds text, not a flat color")
    shot("card-before-click.png")
    known = editors_started()
    click_card()
    ed = Editor(known)
    check(ed.file == original, "the card opened the editor on its own file")
    check(wait_for("the card to leave", lambda: "editor started" in log_text()), "the service started the editor")
    ed.calibrate()
    ed.redact(*REDACT)
    shot("card-redacted.png")
    check(ed.save(), "Ctrl+S saved")
    check(paste() == read(original), "after Save the clipboard holds the saved picture")
    ed.redact((REDACT[0][0], REDACT[1][1] + 20), (REDACT[1][0], REDACT[1][1] + 60))
    send("chord ctrl+q", settle=0.8)
    shot("card-close-prompt.png")
    send("key esc", settle=0.4)
    check(ed.close_with_save(), "Close with Save closes the window")
    saved = read(original)
    check(saved != original_bytes, "the file was replaced")
    # Two redactions, one saved and one closed with: the second is 20 to 60 pixels below the first.
    redacted_ok(kept, original, "card", ((REDACT[0][0], REDACT[0][1]), (REDACT[1][0], REDACT[1][1] + 60)))
    check(paste() == saved, "after the editor is gone the clipboard holds the saved picture")
    check(paste() != original_bytes, "the clipboard never holds the unredacted picture")
    stop_service()


def open_by_hand(path):
    """Starts the editor on `path` as `edit FILE` would, the way Open with does."""
    known = editors_started()
    nest("bg", f"hand{known}", WRAPPER, "edit", path)
    return Editor(known)


def scenario_stopped():
    print("== stopped: no service", flush=True)
    start_service()
    original = capture()
    stop_service()
    kept = keep_copy(original, "stopped-original.png")
    original_bytes = read(original)
    run_in("sh", "-c", f"wl-copy --type image/png < '{original}' > /dev/null 2>&1")
    time.sleep(0.5)
    check(paste() == original_bytes, "the unredacted picture is on the clipboard, held by another program")
    ed = open_by_hand(original)
    ed.calibrate()
    ed.redact(*REDACT)
    send("chord ctrl+c", settle=1.5)
    copied = paste()
    check(copied is not None and copied != original_bytes, "Copy puts the picture with its marks on the clipboard while the window is open")
    check(ed.close_with_save(), "Close with Save closes the window without a service")
    saved = read(original)
    redacted_ok(kept, original, "stopped")
    check(paste() != original_bytes, "the unredacted picture is not on the clipboard after the editor closed")


def scenario_killed():
    print("== killed: the service dies while the editor is open", flush=True)
    start_service()
    original = capture()
    kept = keep_copy(original, "killed-original.png")
    original_bytes = read(original)
    known = editors_started()
    click_card()
    ed = Editor(known)
    ed.calibrate()
    ed.redact(*REDACT)
    stop_service(kill=True)
    begun = time.time()
    check(ed.close_with_save(), "Close with Save closes the window after the service was killed")
    check(time.time() - begun < 20, f"it took {time.time() - begun:.1f} s")
    redacted_ok(kept, original, "killed")
    check(paste() != original_bytes, "the unredacted picture is not on the clipboard")


def scenario_two():
    print("== two: two editors on two files", flush=True)
    start_service()
    a = capture()
    kept_a = keep_copy(a, "two-a.png")
    known = editors_started()
    click_card()
    ed_a = Editor(known)
    time.sleep(1.2)
    b = capture()
    check(a != b, "two files")
    kept_b = keep_copy(b, "two-b.png")
    known = editors_started()
    click_card()
    ed_b = Editor(known)
    check(ed_a.file == a and ed_b.file == b, "each card opened its own file")
    box_b = ((100, 100), (400, 200))
    ed_b.calibrate()
    ed_b.redact(*box_b)
    shot("two-both-open.png")
    check(ed_b.close_with_save(), "the second editor saves and closes")
    check(ed_a.running(), "the first editor is still open")
    redacted_ok(kept_b, b, "second file", box_b)
    check(read(a) == read(kept_a), "the first file is untouched by the second editor")
    ed_a.calibrate()
    ed_a.redact(*REDACT)
    check(ed_a.close_with_save(), "the first editor saves and closes")
    redacted_ok(kept_a, a, "first file")
    check(paste() == read(a), "the clipboard holds the picture saved last")
    stop_service()


def scenario_gone():
    print("== gone: a card is deleted while its file is open in the editor", flush=True)
    start_service()
    original = capture()
    ed = open_by_hand(original)
    ed.calibrate()
    delete = (1684 + 8 + 2 * 70 + 32, 1064 - 8 - 14)
    send(f"move {delete[0] - 3} {delete[1] - 3}", f"move {delete[0]} {delete[1]}", "wait 0.4", "down", "wait 0.05", "up")
    check(wait_for("the file to go", lambda: not os.path.exists(original)), "Delete on the card moved the file to the trash")
    ed.redact(*REDACT)
    n = ed.log().count("saved ")
    send("chord ctrl+s", settle=1.5)
    shot("gone-banner.png")
    check(ed.log().count("saved ") == n and not os.path.exists(original), "saving does not bring the file back")
    check(ed.running(), "the editor stays open with its marks")
    os.kill(ed.pid, 15)
    stop_service()


def scenario_shots():
    """The pictures for the README: thumbnail with its buttons, a pin, the editor with marks."""
    print("== shots: pictures for the README", flush=True)
    start_service()
    capture()
    time.sleep(0.8)
    x, y = CARD_PICTURE
    send(f"move {x - 3} {y - 3}", f"move {x} {y}", "wait 0.6")
    shot("readme-thumbnail.png")
    pin = (1684 + 8 + 70 + 32, 1064 - 8 - 14)
    send(f"move {pin[0]} {pin[1]}", "wait 0.3", "down", "wait 0.05", "up", "move 300 300", "wait 1.5")
    shot("readme-pin.png")
    send("move 960 540", "wait 0.3", "down", "wait 0.04", "up", "wait 0.08", "down", "wait 0.04", "up", "wait 0.5")
    time.sleep(5)
    taken = capture()
    # The notes window is not always where it started: its selected row, which is green, tells where it is.
    found = probe("find", taken, 58, 125, 92, 8, 0, 0, W, H)
    ox, oy = int(found[1]) - 148, int(found[2]) - 77
    known = editors_started()
    click_card()
    ed = Editor(known)
    ed.calibrate()
    ed.redact((ox + 320, oy + 117), (ox + 750, oy + 169))
    ed.calibrate()
    marks = (("key a", (ox - 170, oy + 295), (ox + 15, oy + 133)), ("key r", (ox + 300, oy + 335), (ox + 700, oy + 377)))
    for tool, a, b in marks:
        (ax, ay), (bx, by) = ed.to_screen(a, (W, H)), ed.to_screen(b, (W, H))
        send(tool, f"move {ax:.0f} {ay:.0f}", "down", f"move {(ax + bx) / 2:.0f} {(ay + by) / 2:.0f}", f"move {bx:.0f} {by:.0f}", "up", settle=0.3)
    send("move 1700 120", "wait 0.5")
    shot("readme-editor.png")
    os.kill(ed.pid, 15)
    stop_service()


SCENARIO_FUNCS = {"card": scenario_card, "stopped": scenario_stopped, "killed": scenario_killed,
                  "two": scenario_two, "gone": scenario_gone, "shots": scenario_shots}
setup()
try:
    for name in SCENARIOS:
        SCENARIO_FUNCS[name]()
finally:
    nest("stop")
print("join-check: " + ("FAILED: " + "; ".join(failures) if failures else "ok"), flush=True)
sys.exit(1 if failures else 0)
