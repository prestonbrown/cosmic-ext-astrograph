"""The editor's end-to-end check: drives the real window in a vdesk virtual desktop with pointer and key events
and compares the saved file's pixels with hand-written expectations.

usage: editor-check.py EDITOR_BINARY WORKDIR SHOTDIR [scenario ...]
Scenarios: marks (draw, select, move, delete, undo, redact, crop, save, reopen), close (the unsaved-marks prompt),
narrow (600 px wide, light and dark), perf (pointer event to redraw on a 5120x2160 picture), text, scale,
safety (save notes, the clipboard after Close with Save),
ocr (Copy text: whole picture, a dragged area, redactions never read, no Tesseract, closing mid-read),
help (menus, the list of keys, About, a dialog answered by keys, a 360 wide window),
menus (File, Save by pointer, Tab while typing, closing beside an open file chooser),
dialogs (the close question by keys, Save as through the system chooser, toasts, drawers and the style popover,
dark and light at 100 % and 125 %).
"""
import importlib.util
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import zlib

BIN, WORK, SHOTS = sys.argv[1], sys.argv[2], sys.argv[3]
SCENARIOS = sys.argv[4:] or ["marks", "close", "narrow", "perf", "scale", "text", "safety", "ocr", "help", "menus",
                             "dialogs"]
HERE = os.path.dirname(os.path.abspath(__file__))
NAME = os.environ.get("VDESK_NAME", "astroedit")
RUN = f"/run/user/{os.getuid()}/vdesk-{NAME}"
NO_SERVICE = os.path.join(WORK, "no-service.sock")
for var in ("WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS"):
    os.environ.pop(var, None)
os.environ["VDESK_NAME"] = NAME
os.makedirs(WORK, exist_ok=True)
os.makedirs(SHOTS, exist_ok=True)

spec = importlib.util.spec_from_file_location("fixture", os.path.join(HERE, "editor-fixture.py"))
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)

failures = []


def check(ok, what):
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    if not ok:
        failures.append(what)


def sh(*cmd, **kw):
    return subprocess.run(cmd, check=kw.pop("check", True), capture_output=True, text=True, **kw)


def read_png(path):
    d = open(path, "rb").read()
    pos, idat, w = 8, b"", 0
    ch = 3
    while pos < len(d):
        n = struct.unpack(">I", d[pos:pos + 4])[0]
        kind = d[pos + 4:pos + 8]
        body = d[pos + 8:pos + 8 + n]
        if kind == b"IHDR":
            w, h, depth, color = struct.unpack(">IIBB", body[:10])
            assert depth == 8 and color in (2, 6), (depth, color)
            ch = 3 if color == 2 else 4
        elif kind == b"IDAT":
            idat += body
        pos += 12 + n
    raw = zlib.decompress(idat)
    stride = w * ch
    rows, prev = [], bytearray(stride)
    for y in range(h):
        f = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride):
            a = line[i - ch] if i >= ch else 0
            b = prev[i]
            c = prev[i - ch] if i >= ch else 0
            if f == 1:
                line[i] = (line[i] + a) & 255
            elif f == 2:
                line[i] = (line[i] + b) & 255
            elif f == 3:
                line[i] = (line[i] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[i] = (line[i] + pr) & 255
        rows.append(line)
        prev = line
    return w, h, ch, rows


class Rig:
    def __init__(self, size, config=None, scale=1.0):
        # `w` and `h` are logical, as pointer positions are; the output has `scale` times as many pixels.
        self.w, self.h = size
        self.scale = scale
        sh("vdesk", "stop", check=False)
        sh("vdesk", "start", f"{round(self.w * scale)}x{round(self.h * scale)}")
        if scale != 1.0:
            sh("vdesk", "sh", "swaymsg", "output", "HEADLESS-1", "scale", str(scale))
        wl = sh("vdesk", "sh", "sh", "-c", "echo $XDG_RUNTIME_DIR/$WAYLAND_DISPLAY").stdout.strip()
        assert wl != f"/run/user/{os.getuid()}/wayland-1", "refusing the live session"
        self.sock = os.path.join(WORK, "vinput.sock")
        if os.path.exists(self.sock):
            os.unlink(self.sock)
        self.vinput = subprocess.Popen(
            ["python3", "-I", os.path.join(HERE, "vinput.py"), wl, str(self.w), str(self.h), "--listen", self.sock],
            stdout=open(os.path.join(WORK, "vinput.log"), "w"), stderr=subprocess.STDOUT, start_new_session=True)
        for _ in range(50):
            if os.path.exists(self.sock):
                break
            time.sleep(0.1)
        self.config = config
        self.cursor = None
        # A runtime folder of the editor's own, holding only the virtual desktop's Wayland socket: vdesk's own
        # runtime folder is the live session's, with the sockets of the user's running programs.
        self.runtime = tempfile.mkdtemp(prefix="astro-run-")
        os.symlink(wl, os.path.join(self.runtime, os.path.basename(wl)))
        self.home = os.path.join(WORK, "home")
        for sub_ in ("Pictures", "data", "cache"):
            os.makedirs(os.path.join(self.home, sub_), exist_ok=True)

    def stop(self):
        self.vinput.terminate()
        shutil.rmtree(self.runtime, ignore_errors=True)
        # vdesk stop deletes its folder; the editor's log stays in the work folder for a failure to be read.
        if os.path.exists(f"{RUN}/run.log"):
            shutil.copy(f"{RUN}/run.log", os.path.join(WORK, "run.log"))
        sh("vdesk", "stop", check=False)

    def launch(self, path, dark=True, perf=False, binary=None, opens=True, env_extra=(), profile=None):
        cfg = os.path.join(WORK, f"config-{profile}" if profile else "config-dark" if dark else "config-light")
        if profile:
            # A made-up theme in the v2 format, never the user's own.
            sh(os.path.join(HERE, "theme-profile.sh"), cfg, profile)
        else:
            mode = os.path.join(cfg, "cosmic", "com.system76.CosmicTheme.Mode", "v1")
            os.makedirs(mode, exist_ok=True)
            open(os.path.join(mode, "is_dark"), "w").write("true" if dark else "false")
        state = os.path.join(WORK, "state")
        os.makedirs(state, exist_ok=True)
        # About shows the installed icon: a data folder that holds it, before the system's.
        data = os.path.join(WORK, "share")
        icons = os.path.join(data, "icons", "hicolor", "scalable", "apps")
        os.makedirs(icons, exist_ok=True)
        shutil.copy(os.path.join(HERE, "..", "res", "io.github.prestonbrown.cosmic-ext-astrograph.svg"), icons)
        dirs = f"{data}:{os.environ.get('XDG_DATA_DIRS') or '/usr/local/share:/usr/share'}"
        # vdesk shares the live XDG_RUNTIME_DIR: without its own socket path the editor would hand pictures to a
        # service running on the user's desktop. No service listens here, so copies stay in the virtual desktop.
        env = ["env", f"XDG_RUNTIME_DIR={self.runtime}", f"HOME={self.home}", f"XDG_DATA_HOME={self.home}/data",
               f"XDG_CACHE_HOME={self.home}/cache", f"XDG_CONFIG_HOME={cfg}", f"XDG_STATE_HOME={state}", f"XDG_DATA_DIRS={dirs}", f"ASTROGRAPH_SOCKET={NO_SERVICE}",
               "ASTROGRAPH_EDITOR_TRACE=1"]
        if perf:
            env.append("ASTROGRAPH_EDITOR_PERF=1")
        env += list(env_extra)
        self.mark = os.path.getsize(f"{RUN}/run.log") if os.path.exists(f"{RUN}/run.log") else 0
        out = sh("vdesk", "run", *env, binary or BIN, path).stdout
        self.pid = int(re.search(r"started pid (\d+)", out)[1])
        self.wait_log("opened|open failed")
        with open(f"/proc/{self.pid}/environ", "rb") as f:
            seen = dict(v.split("=", 1) for v in f.read().decode(errors="replace").split("\0") if "=" in v)
        assert seen["XDG_RUNTIME_DIR"] == self.runtime and seen["HOME"] == self.home, "the editor's folders"
        assert seen["DBUS_SESSION_BUS_ADDRESS"] != f"unix:path=/run/user/{os.getuid()}/bus", "the live bus"
        if not opens:
            time.sleep(0.5)
            return
        self.wait_log("Resized")
        time.sleep(0.8)
        m = re.findall(r"Resized\(Size \{ width: ([\d.]+), height: ([\d.]+) \}\)", self.log())
        self.surface = (float(m[-1][0]), float(m[-1][1]))
        self.calibrate()

    def log(self):
        with open(f"{RUN}/run.log", errors="replace") as f:
            if os.path.getsize(f"{RUN}/run.log") < self.mark:
                self.mark = 0
            f.seek(self.mark)
            return f.read()

    def wait_log(self, pattern, timeout=20):
        end = time.time() + timeout
        while time.time() < end:
            if re.search(pattern, self.log()):
                return True
            time.sleep(0.1)
        return False

    def send(self, *lines, settle=0.0):
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(10)
        s.connect(self.sock)
        f = s.makefile("rw")
        for line in lines:
            f.write(line + "\n")
            f.flush()
            ans = f.readline().strip()
            assert ans == "done", (line, ans)
        s.close()
        time.sleep(settle)

    def calibrate(self):
        """Finds where the picture area's top left is on screen from the editor's own pointer trace."""
        self.send("move 300 300", "move 310 320")
        self.wait_log(r"Move\(", timeout=30)
        time.sleep(0.3)
        m = re.findall(r"Move\(Point \{ x: ([\d.]+), y: ([\d.]+) \}\)", self.log())
        x, y = float(m[-1][0]), float(m[-1][1])
        self.origin = (310 - x, 320 - y)

    def recalibrate(self):
        """Calibrates again after the banner appeared or went: it moves the picture area."""
        time.sleep(0.5)
        m = re.findall(r"Resized\(Size \{ width: ([\d.]+), height: ([\d.]+) \}\)", self.log())
        self.surface = (float(m[-1][0]), float(m[-1][1]))
        self.calibrate()

    def to_screen(self, p, pic):
        sw, sh_ = self.surface
        s = min((sw - 48) / pic[0], (sh_ - 48) / pic[1], 1.0 / self.scale)  # a 24 px margin around a fitted picture
        return (self.origin[0] + sw / 2 + (p[0] - pic[0] / 2) * s, self.origin[1] + sh_ / 2 + (p[1] - pic[1] / 2) * s)

    def drag(self, a, b, pic, steps=4, mods=()):
        (ax, ay), (bx, by) = self.to_screen(a, pic), self.to_screen(b, pic)
        cmds = [f"press {m}" for m in mods]
        cmds += [f"move {ax:.0f} {ay:.0f}", "down"]
        for i in range(1, steps + 1):
            cmds.append(f"move {ax + (bx - ax) * i / steps:.0f} {ay + (by - ay) * i / steps:.0f}")
        cmds += ["up"] + [f"release {m}" for m in reversed(mods)]
        self.send(*cmds, settle=0.25)

    def click(self, p, pic):
        x, y = self.to_screen(p, pic)
        self.send(f"move {x:.0f} {y:.0f}", "down", "up", settle=0.25)

    def shot(self, name):
        path = os.path.join(SHOTS, name)
        sh("vdesk", "shot", path)
        return path

    def running(self):
        """True while the editor this rig started is alive (a zombie is not)."""
        try:
            with open(f"/proc/{self.pid}/stat") as f:
                return f.read().rsplit(")", 1)[1].split()[0] != "Z"
        except OSError:
            return False

    def close_editor(self):
        """Stops the editor this rig started, by its process id."""
        if self.running():
            os.kill(self.pid, 15)
        time.sleep(0.5)


def near(a, b, tol):
    return all(abs(x - y) <= tol for x, y in zip(a, b))


def px(rows, ch, x, y):
    return tuple(rows[y][x * ch:x * ch + 3])


RED = (0xe5, 0x39, 0x35)
BLACK = (0, 0, 0)
YELLOW = (0xff, 0xe0, 0x00)


def scenario_marks():
    print("== marks", flush=True)
    pw, ph = 1600, 900
    pic = (pw, ph)
    d = os.path.join(WORK, "marks")
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    path = os.path.join(d, "a.png")
    sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, str(pw), str(ph))
    rig = Rig((1200, 800))
    try:
        rig.launch(path)
        r = rig
        # Arrow, line, rectangle, ellipse.
        r.send("key a"); r.drag((100, 100), (400, 100), pic)
        r.send("key l"); r.drag((100, 780), (400, 780), pic)
        r.send("key r"); r.drag((100, 500), (300, 650), pic)
        r.send("key e"); r.drag((1250, 150), (1450, 300), pic)
        # Pen and highlighter.
        r.send("key p"); r.drag((1000, 600), (1100, 650), pic); r.drag((1100, 650), (1200, 600), pic)
        r.send("key h"); r.drag((900, 800), (1300, 800), pic)
        # Text: type, then finish.
        r.send("key t"); r.click((900, 350), pic); r.send("text hi", "key esc", settle=0.3)
        # Steps number themselves.
        r.send("key n"); r.click((1300, 400), pic); r.click((1400, 400), pic)
        # A rectangle moved with Select, one deleted and brought back with undo.
        r.send("key r"); r.drag((600, 500), (750, 600), pic); r.drag((600, 700), (700, 760), pic)
        r.send("key s")
        r.click((675, 500), pic)  # select the first (top edge)
        r.drag((675, 500), (675, 600), pic)  # moved down by 100
        r.click((650, 700), pic); r.send("key delete", settle=0.2)
        r.send("chord ctrl+z", settle=0.2)  # the deletion is undone
        # Redactions: solid, then blocks (the Blocks button is in the style panel).
        r.send("key b"); r.drag((200, 300), (500, 400), pic)
        bx = r.w - 134
        r.send(f"move {bx} 227", "down", "up", settle=0.2)
        r.drag((900, 100), (1100, 250), pic)
        r.shot("marks.png")
        # Crop to most of the picture, then save.
        r.send("key c"); r.drag((50, 50), (1500, 850), pic)
        r.send("chord ctrl+s", settle=1.0)
        check(r.wait_log("saved \\d+x\\d+"), "Ctrl+S saved")
        r.shot("saved.png")
        w, h, ch, rows = read_png(path)
        check(abs(w - 1450) <= 4 and abs(h - 800) <= 4, f"crop gave {w}x{h}, about 1450x800")
        ox, oy = 50, 50  # crop origin within the picture (+-2)
        orig = lambda x, y: fixture.pixel(x + ox, y + oy, pw, ph)
        # Solid redaction (picture 200..500 x 300..400): interior exactly the redaction color.
        inner = [px(rows, ch, x - ox, y - oy) for x in range(210, 490, 7) for y in range(310, 390, 7)]
        check(all(p == BLACK for p in inner), "solid redaction interior is exactly its color")
        # Blocks (900..1100 x 100..250): gray, and varied.
        g = [px(rows, ch, x - ox, y - oy) for x in range(910, 1090, 5) for y in range(110, 240, 5)]
        check(all(p[0] == p[1] == p[2] for p in g) and len({p[0] for p in g}) >= 8,
              "block redaction is varied grays")
        check(all(48 <= p[0] < 208 for p in g), "block grays are in range 48..207")
        # Untouched picture stays equal to the original (gradient, +-3 for the crop's rounding).
        far = [(150, 420), (800, 100), (1000, 500), (1450, 700), (1500, 100)]
        check(all(near(px(rows, ch, x - ox, y - oy), orig(x - ox, y - oy), 3) for x, y in far),
              "pixels no mark touches are the original's")
        # Arrow and line shafts are red, a few pixels off them are not.
        has_red = lambda x, y, rad=5: any(near(px(rows, ch, xx - ox, yy - oy), RED, 12)
                                          for xx in range(x - rad, x + rad + 1) for yy in range(y - rad, y + rad + 1))
        check(has_red(250, 100, 3), "arrow shaft is drawn")
        check(has_red(250, 780, 3), "line is drawn")
        check(has_red(200, 500, 4) and not has_red(200, 575, 8), "rectangle outline only")
        check(has_red(1350, 150, 4) and not has_red(1350, 225, 8), "ellipse outline only")
        # Moved rectangle: its top edge is now at y=600 and no longer at 500.
        check(has_red(675, 600, 4) and not has_red(675, 500, 4), "Select moved the rectangle")
        check(has_red(650, 700, 4), "undo brought back the deleted rectangle")
        check(has_red(1050, 625, 5), "pen stroke is drawn")
        # Highlighter: background mixed with its own yellow at alpha 100/255.
        hx, hy = 1100, 800
        bg = orig(hx - ox, hy - oy)
        want = tuple(round(b * (155 / 255) + c * (100 / 255)) for b, c in zip(bg, YELLOW))
        check(near(px(rows, ch, hx - ox, hy - oy), want, 6), f"highlighter blends: {px(rows, ch, hx-ox, hy-oy)} vs {want}")
        # Steps: two red circles of radius 21, numbers inside.
        check(has_red(1300, 400 - 18, 2) and has_red(1400, 400 - 18, 2), "step circles are drawn")
        # Text ink near (900, 350).
        ink = sum(1 for x in range(900, 960) for y in range(350, 385)
                  if not near(px(rows, ch, x - ox, y - oy), orig(x - ox, y - oy), 25))
        check(ink > 30, f"text has ink ({ink} pixels)")
        # The folder holds only the picture: no copy, no temp file.
        check(sorted(os.listdir(d)) == ["a.png"], f"folder holds {sorted(os.listdir(d))}")
        r.close_editor()
        # Reopen: the file opens at the cropped size and the marks are part of it.
        r.launch(path)
        check(re.search(rf"opened {w}x{h}", r.log()) is not None, "reopened at the saved size")
        r.shot("reopened.png")
        r.send("chord ctrl+z", settle=0.2)
        r.close_editor()
    finally:
        rig.stop()


def scenario_close():
    print("== close", flush=True)
    pic = (1600, 900)
    d = os.path.join(WORK, "close")
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    path = os.path.join(d, "a.png")
    sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, "1600", "900")
    before = open(path, "rb").read()
    rig = Rig((1200, 800))
    try:
        r = rig
        r.launch(path)
        r.send("key r"); r.drag((100, 500), (300, 650), pic)
        r.send("chord ctrl+q", settle=0.6)
        r.shot("close-prompt.png")
        # Cancel (leftmost of the buttons is found by the screenshot-checked layout below).
        r.send("key esc", settle=0.3)
        check(open(path, "rb").read() == before, "Esc on the prompt cancels and changes nothing")
        r.send("chord ctrl+q", settle=0.6)
        bx, by = CLOSE_BUTTONS["discard"]
        r.send(f"move {bx} {by}", "down", "up", settle=0.8)
        r.shot("after-discard.png")
        check(not r.running(), "Discard closes the window")
        check(open(path, "rb").read() == before, "Discard leaves the file alone")
        # Save closes too and writes.
        r.launch(path)
        r.send("key r"); r.drag((100, 500), (300, 650), pic)
        r.send("chord ctrl+q", settle=0.6)
        bx, by = CLOSE_BUTTONS["save"]
        r.send(f"move {bx} {by}", "down", "up", settle=1.0)
        check(open(path, "rb").read() != before, "Save writes the file")
        check(not r.running(), "Save closes the window")
        # Problems: a missing file, a non-picture, and no marks lost on a failed save.
        for name, content in (("gone.png", None), ("text.png", b"hello")):
            p = os.path.join(d, name)
            if content is not None:
                open(p, "wb").write(content)
            r.launch(p, opens=False)
            r.shot(f"error-{name}")
            check(r.wait_log("open failed"), f"{name}: a plain message, no crash")
            r.close_editor()
        # The file vanishes while editing: Save says so and the marks stay.
        r.launch(path)
        r.send("key r"); r.drag((100, 500), (300, 650), pic)
        os.unlink(path)
        r.send("chord ctrl+s", settle=0.6)
        check(not os.path.exists(path), "a vanished file is not recreated by Save")
        r.shot("vanished.png")
        r.send("chord ctrl+z", settle=0.3)
        r.close_editor()
    finally:
        rig.stop()


CLOSE_BUTTONS = {"save": (829, 449), "discard": (379, 449), "cancel": (752, 449)}


def scenario_narrow():
    print("== narrow", flush=True)
    d = os.path.join(WORK, "narrow")
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    path = os.path.join(d, "a.png")
    sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, "1600", "900")
    pic = (1600, 900)
    for size, tag in (((1200, 800), "1200"), ((600, 800), "600")):
        for dark in (True, False):
            rig = Rig(size)
            try:
                rig.launch(path, dark=dark)
                shade = "dark" if dark else "light"
                rig.send("key b"); rig.drag((200, 300), (500, 400), pic)
                rig.send("key a"); rig.drag((700, 700), (1000, 500), pic)
                rig.send("key s"); rig.click((250, 300), pic)
                rig.shot(f"editor-{tag}-{shade}.png")
                if size[0] < 700:
                    rig.send(f"move {size[0] - 150} 60", "down", "up", settle=0.4)
                    rig.shot(f"editor-{tag}-{shade}-style.png")
                rig.send("chord ctrl+z", "chord ctrl+z", settle=0.2)
                rig.close_editor()
            finally:
                rig.stop()


def scenario_perf():
    print("== perf", flush=True)
    d = os.path.join(WORK, "perf")
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, "big.png")
    if not os.path.exists(path):
        sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, "5120", "2160")
    pic = (5120, 2160)
    rig = Rig((1200, 800))
    try:
        r = rig
        r.launch(path, perf=True)
        r.send("key b"); r.drag((600, 600), (1400, 900), pic)
        r.send("key s"); r.click((1000, 750), pic)
        # A long drag in many small steps, the way a hand moves.
        sx, sy = r.to_screen((1000, 750), pic)
        cmds = [f"move {sx:.0f} {sy:.0f}", "down"]
        for i in range(1, 121):
            cmds += [f"move {sx + i * 3:.0f} {sy + (i % 40) * 2:.0f}", "wait 0.02"]
        cmds.append("up")
        r.send(*cmds, settle=0.5)
        r.send("chord ctrl+z", "chord ctrl+z", settle=0.3)
        r.send("chord ctrl+q", settle=1.0)
        m = re.search(r"redraw n=(\d+) p50=([\d.]+)ms p95=([\d.]+)ms max=([\d.]+)ms", r.log())
        check(m is not None, "the editor reported its redraw times")
        if m:
            n, p50, p95, mx = int(m[1]), float(m[2]), float(m[3]), float(m[4])
            print(f"measured: pointer event to redraw on 5120x2160, {n} events: p50 {p50} ms, p95 {p95} ms, max {mx} ms",
                  flush=True)
            check(p95 <= 16.0, f"p95 {p95} ms is within 16 ms")
    finally:
        rig.stop()


def scenario_text():
    print("== text", flush=True)
    d = os.path.join(WORK, "text")
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    path = os.path.join(d, "a.png")
    pic = (1000, 600)
    sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, str(pic[0]), str(pic[1]))
    rig = Rig((1200, 800))
    try:
        r = rig
        r.launch(path)
        # A: "cd" at y 100 (edited again later). C: "cd" at y 250. B: "abcd" at y 400, then Home and two Deletes.
        r.send("key t")
        r.click((100, 100), pic); r.send("text cd", "key esc", settle=0.3)
        r.click((100, 250), pic); r.send("text cd", "key esc", settle=0.3)
        r.click((100, 400), pic); r.send("text abcd", "key home", "key delete", "key delete", "key esc", settle=0.3)
        # A double click on A with the Select tool edits it again: End, then one more letter.
        r.send("key s")
        x, y = r.to_screen((110, 115), pic)
        r.send(f"move {x:.0f} {y:.0f}", "down", "up", "wait 0.1", "down", "up", settle=0.3)
        r.send("key end", "text e", "key esc", settle=0.3)
        r.send("chord ctrl+s", settle=1.0)
        check(r.wait_log("saved \\d+x\\d+"), "Ctrl+S saved")
        w, h, ch, rows = read_png(path)

        def extent(y0, y1):
            xs = [x for x in range(0, 500) for y in range(y0, y1)
                  if near(px(rows, ch, x, y), RED, 40)]
            return (min(xs), max(xs)) if xs else None
        a_, c_, b_ = extent(95, 175), extent(245, 325), extent(395, 475)
        print(f"text extents: A {a_}, C {c_}, B {b_}", flush=True)
        check(None not in (a_, c_, b_), "all three texts have ink")
        if None not in (a_, c_, b_):
            wd = lambda e: e[1] - e[0]
            check(abs(wd(b_) - wd(c_)) <= 2, "Home and Delete removed the first two letters")
            check(wd(a_) - wd(c_) >= 10, "the double click edited A again and End put the letter after it")
    finally:
        rig.stop()


def write_stripes(path, w, h):
    """A picture whose left half is 1 px black and white vertical stripes: any resampling turns them gray."""
    import struct
    import zlib
    rows = b""
    for y in range(h):
        row = bytearray()
        for x in range(w):
            v = 0 if x % 2 == 0 else 255
            row += bytes((v, v, v)) if x < w // 2 else bytes((0x40, 0x80, 0xc0))
        rows += b"\0" + bytes(row)

    def chunk(kind, data):
        c = struct.pack(">I", len(data)) + kind + data
        return c + struct.pack(">I", zlib.crc32(kind + data))
    png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
    open(path, "wb").write(png)


def scenario_scale():
    print("== scale", flush=True)
    d = os.path.join(WORK, "scale")
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, "stripes.png")
    write_stripes(path, 400, 300)
    for factor in ("1.5", "1.25"):
        rig = Rig((1200, 800))
        try:
            sh("vdesk", "sh", "swaymsg", "output", "*", "scale", factor)
            time.sleep(0.5)
            rig.launch(path)
            shot = rig.shot(f"scale-{factor}.png")
            w, h, ch, rows = read_png(shot)
            # Find a row inside the picture and look at the longest run of stripe pixels in it.
            y = h // 2
            pure = [x for x in range(w) if rows[y][x * ch] in (0, 255)]
            exact = len(pure)
            # Inside the striped span every pixel must be pure.
            grays = [x for x in range(min(pure), max(pure) + 1) if rows[y][x * ch] not in (0, 255)] if pure else [0]
            print(f"scale {factor}: output {w}x{h}, {exact} pure stripe pixels, {len(grays)} impure pixels inside the striped span of row {y}",
                  flush=True)
            check(exact >= 150, f"scale {factor}: the stripes arrive as pure black and white device pixels")
            check(len(grays) <= 2, f"scale {factor}: no gray from resampling")
        finally:
            rig.stop()


def vdesk_paste():
    """The clipboard's picture as another client sees it in the virtual desktop, or None."""
    r = subprocess.run(["vdesk", "sh", "timeout", "5", "wl-paste", "--no-newline", "--type", "image/png"],
                       capture_output=True)
    return r.stdout if r.returncode == 0 and r.stdout else None


def scenario_safety():
    print("== safety", flush=True)
    pic = (1600, 900)
    d = os.path.join(WORK, "safety")
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    shutil.rmtree(os.path.join(WORK, "state"), ignore_errors=True)
    path = os.path.join(d, "a.png")
    sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, "1600", "900")
    rig = Rig((1200, 800))
    try:
        r = rig
        # The first save with a redaction: the notes stay on screen after the copy, and both markers are written.
        r.launch(path)
        r.send("key b"); r.drag((200, 300), (500, 400), pic)
        r.send("chord ctrl+s", settle=1.5)
        check(r.wait_log("saved \\d+x\\d+"), "Ctrl+S saved")
        r.shot("safety-first-save.png")
        sd = os.path.join(WORK, "state", "cosmic-ext-astrograph")
        check(os.path.exists(os.path.join(sd, "editor-notice-seen")), "the first-save marker is written")
        check(os.path.exists(os.path.join(sd, "editor-redaction-notice-seen")), "the redaction marker is written")
        r.close_editor()

        # Close with Save: a clipboard that still holds the opened picture is emptied.
        sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, "1600", "900")
        sh("vdesk", "sh", "sh", "-c", f"wl-copy --type image/png < '{path}' > /dev/null 2>&1")
        time.sleep(0.5)
        check(vdesk_paste() == open(path, "rb").read(), "the clipboard holds the opened picture")
        r.launch(path)
        r.send("key r"); r.drag((100, 500), (300, 650), pic)
        r.send("key b"); r.drag((200, 300), (500, 400), pic)
        r.send("chord ctrl+q", settle=0.6)
        bx, by = CLOSE_BUTTONS["save"]
        r.send(f"move {bx} {by}", "down", "up", settle=2.0)
        check(not r.running(), "Save closes the window")
        check(re.search(r"clipboard: Cleared", r.log()), "with no service, the editor empties the clipboard")
        check(vdesk_paste() is None, "the unredacted picture is gone from the clipboard")

        # Something else on the clipboard stays.
        sh("vdesk", "sh", "sh", "-c", "printf other | wl-copy --type text/plain > /dev/null 2>&1")
        r.launch(path)
        r.send("key b"); r.drag((200, 300), (500, 400), pic)
        r.send("chord ctrl+q", settle=0.6)
        r.send(f"move {bx} {by}", "down", "up", settle=2.0)
        text = subprocess.run(["vdesk", "sh", "timeout", "5", "wl-paste", "--no-newline"], capture_output=True).stdout
        check(text == b"other", f"a clipboard with other content is left alone ({text!r})")
    finally:
        rig.stop()


def vdesk_paste_words():
    """The clipboard's text as another client sees it, as words one space apart; None when it offers none."""
    r = subprocess.run(["vdesk", "sh", "timeout", "5", "wl-paste", "--no-newline", "--type", "text/plain"],
                       capture_output=True)
    return " ".join(r.stdout.decode(errors="replace").split()) if r.returncode == 0 else None


def wait_words(want, timeout=40):
    end = time.time() + timeout
    got = None
    while time.time() < end:
        got = vdesk_paste_words()
        if got == want:
            return True, got
        time.sleep(0.4)
    return False, got


def scenario_ocr():
    print("== ocr", flush=True)
    pic = (900, 330)
    d = os.path.join(WORK, "ocr")
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    path = os.path.join(d, "a.png")
    shutil.copy(os.path.join(HERE, "ocr-fixture.png"), path)
    rig = Rig((1200, 800))
    try:
        r = rig
        # Whole picture, by the shortcut.
        r.launch(path)
        r.send("chord ctrl+shift+c", settle=0.5)
        ok, got = wait_words("Quarterly report 2026 Account TOPSECRET Totals are final")
        check(ok, f"Ctrl+Shift+C copies every line of the picture ({got!r})")
        r.shot("ocr-whole.png")
        # A dragged area: only the first line.
        r.recalibrate()
        r.send("key g"); r.drag((20, 15), (880, 105), pic)
        r.shot("ocr-area.png")
        ok, got = wait_words("Quarterly report 2026")
        check(ok, f"a dragged area copies only its text ({got!r})")
        # A redaction: its words are never read, whole picture or area.
        r.recalibrate()
        r.send("key b"); r.drag((222, 120), (520, 175), pic)
        r.send("chord ctrl+shift+c", settle=0.5)
        ok, got = wait_words("Quarterly report 2026 Account Totals are final")
        check(ok, f"a redacted word is not copied ({got!r})")
        r.shot("ocr-redacted.png")
        r.recalibrate()
        r.send("key g"); r.drag((225, 118), (700, 190), pic)
        time.sleep(4)
        check(r.wait_log("text: NoText", timeout=30), "an area that is only a redaction finds no text")
        check(vdesk_paste_words() == "Quarterly report 2026 Account Totals are final",
              "the clipboard keeps the earlier text when nothing was found")
        r.shot("ocr-no-text.png")
        r.close_editor()

        # No Tesseract: the editor says so and copies nothing.
        empty = os.path.join(d, "empty")
        os.makedirs(empty)
        sh("vdesk", "sh", "sh", "-c", "printf other | wl-copy --type text/plain > /dev/null 2>&1")
        r.launch(path, env_extra=[f"PATH={empty}"])
        r.send("chord ctrl+shift+c", settle=0.5)
        check(r.wait_log("text: Missing", timeout=20), "without Tesseract the read ends as missing")
        time.sleep(0.5)
        r.shot("ocr-missing.png")
        check(vdesk_paste_words() == "other", "nothing is copied without Tesseract")
        r.close_editor()

        # A redaction drawn while a read runs: the late text must not reach the clipboard.
        late = os.path.join(d, "late")
        os.makedirs(late)
        with open(os.path.join(late, "tesseract"), "w") as f:
            f.write("#!/bin/sh\ncat > /dev/null\nsleep 5\necho 'Account TOPSECRET'\n")
        os.chmod(os.path.join(late, "tesseract"), 0o755)
        sh("vdesk", "sh", "sh", "-c", "printf other | wl-copy --type text/plain > /dev/null 2>&1")
        r.launch(path, env_extra=[f"PATH={late}:/usr/bin:/bin"])
        r.send("chord ctrl+shift+c", settle=0.5)
        r.recalibrate()
        r.send("key b"); r.drag((222, 120), (520, 175), pic)
        time.sleep(8)
        check(vdesk_paste_words() == "other", f"a read that a redaction outran copies nothing ({vdesk_paste_words()!r})")
        r.shot("ocr-outrun.png")
        r.close_editor()

        # Text copied before a redaction is cleared from the clipboard when the redaction is saved.
        shutil.copy(os.path.join(HERE, "ocr-fixture.png"), path)
        r.launch(path)
        r.send("chord ctrl+shift+c", settle=0.5)
        ok, got = wait_words("Quarterly report 2026 Account TOPSECRET Totals are final")
        check(ok, "the text is on the clipboard before the redaction")
        r.recalibrate()
        r.send("key b"); r.drag((222, 120), (520, 175), pic)
        r.send("chord ctrl+q", settle=0.6)
        bx, by = CLOSE_BUTTONS["save"]
        r.send(f"move {bx} {by}", "down", "up", settle=2.0)
        check(not r.running(), "Save closes the window")
        check(vdesk_paste_words() is None, f"the copied text is gone from the clipboard ({vdesk_paste_words()!r})")

        # Closing the window mid-read leaves no Tesseract running.
        fake = os.path.join(d, "fake")
        os.makedirs(fake)
        pidfile = os.path.join(d, "pid")
        with open(os.path.join(fake, "tesseract"), "w") as f:
            f.write(f"#!/bin/sh\necho $$ > '{pidfile}'\ncat > /dev/null\nexec sleep 120\n")
        os.chmod(os.path.join(fake, "tesseract"), 0o755)
        r.launch(path, env_extra=[f"PATH={fake}:/usr/bin:/bin"])
        r.send("chord ctrl+shift+c", settle=0.5)
        end = time.time() + 20
        while not os.path.exists(pidfile) and time.time() < end:
            time.sleep(0.2)
        check(os.path.exists(pidfile), "a slow read is under way")
        pid = int(open(pidfile).read()) if os.path.exists(pidfile) else 0
        r.shot("ocr-reading.png")
        r.close_editor()
        time.sleep(1.0)
        alive = pid and os.path.exists(f"/proc/{pid}") and open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[0] != "Z"
        check(pid and not alive, "closing the window stops the read")
        if alive:
            os.kill(pid, 9)
    finally:
        rig.stop()


def scenario_theme():
    """One screenshot per theme profile, with a rectangle selected, named theme-$THEME_TAG-PROFILE.png."""
    print("== theme", flush=True)
    tag = os.environ.get("THEME_TAG", "after")
    d = os.path.join(WORK, "theme")
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    path = os.path.join(d, "a.png")
    sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, "1600", "900")
    pic = (1600, 900)
    for profile in ("dark", "light", "orange", "square", "round", "spacious", "hc"):
        rig = Rig((1200, 800))
        try:
            rig.launch(path, profile=profile)
            rig.send("key r")
            rig.drag((300, 300), (700, 600), pic)
            rig.send("key s")
            rig.click((500, 300), pic)
            rig.shot(f"theme-{tag}-{profile}.png")
        finally:
            rig.stop()


def scenario_help():
    """The menus, the list of keys, About, a dialog answered by keys alone, and a 360 wide window."""
    print("== help", flush=True)
    d = os.path.join(WORK, "help")
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    path = os.path.join(d, "a.png")
    sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, "1600", "900")
    before = open(path, "rb").read()
    pic = (1600, 900)
    # The drawer covers the right of the window, where this pixel then has the drawer's color.
    probe = (1100, 400)

    def at_probe(r, name):
        _, _, ch, rows = read_png(r.shot(name))
        return px(rows, ch, *probe)

    def until(r, name, ok, at=probe):
        """Takes the screenshot again until the pixel at `at` satisfies `ok`: a busy machine draws late."""
        for _ in range(12):
            _, _, ch, rows = read_png(r.shot(name))
            if ok(px(rows, ch, *at)):
                return True
            time.sleep(0.4)
        return False

    def about(r, shade):
        """View, About: waits for the menu, whose top right corner covers the tools' empty row."""
        spot = (300, 110)
        r.send("move 130 60", settle=0.3)
        _, _, ch, rows = read_png(r.shot(f"help-{shade}-menu.png"))
        bare = px(rows, ch, *spot)
        # On a loaded machine the menu bar can miss a click; every repeat is printed.
        for tries in range(1, 4):
            r.send("move 130 22", "down", "up")
            if until(r, f"help-{shade}-menu.png", lambda c: c != bare, spot):
                break
            print(f"note the View menu did not open on click {tries}, load {open('/proc/loadavg').read().split()[0]}", flush=True)
            r.send("move 130 60", settle=0.3)
        else:
            check(False, "the View menu opens")
        r.send("move 150 202", "down", "up")

    for dark in (True, False):
        shade = "dark" if dark else "light"
        rig = Rig((1200, 800))
        try:
            r = rig
            r.launch(path, dark=dark)
            plain = at_probe(r, f"help-{shade}-plain.png")
            r.send("chord ctrl+shift+slash", settle=1.0)
            check(at_probe(r, f"help-{shade}-keys.png") != plain, "Ctrl+? opens the list of keys")
            r.send("key esc", settle=0.8)
            check(at_probe(r, f"help-{shade}-closed.png") == plain, "Esc closes it")
            about(r, shade)
            check(until(r, f"help-{shade}-about.png", lambda c: c != plain), "About, the last entry of View, opens")
            about(r, shade)
            check(until(r, f"help-{shade}-about-again.png", lambda c: c == plain), "About again closes it")
            about(r, shade)
            until(r, f"help-{shade}-about.png", lambda c: c != plain)
            check(r.running(), "using a menu leaves the editor running")
            r.send("key esc", settle=0.5)
            r.send("key r")
            r.drag((100, 500), (300, 650), pic)
            r.send("chord ctrl+w", settle=0.8)
            r.send("key tab", settle=0.4)
            r.shot(f"help-{shade}-dialog-focus.png")
            r.send("key enter", settle=1.0)
            check(not r.running(), "Tab and Enter answer the close dialog")
            check(open(path, "rb").read() == before, "the first button is Discard")
        finally:
            rig.stop()
        rig = Rig((360, 720))
        try:
            r = rig
            r.launch(path, dark=dark)
            r.shot(f"help-{shade}-360.png")
            r.send("key f1", settle=1.0)
            r.shot(f"help-{shade}-360-keys.png")
            r.close_editor()
            r.launch(os.path.join(d, "none.png"), dark=dark, opens=False)
            r.shot(f"help-{shade}-360-error.png")
            r.send("chord ctrl+w", settle=1.0)
            check(not r.running(), "Ctrl+W closes a window with no picture")
        finally:
            rig.stop()


def scenario_menus():
    """Saving from the menu closes the menu, Tab while typing leaves the text alone, and an open file chooser does not
    keep a closed editor on screen."""
    print("== menus", flush=True)
    d = os.path.join(WORK, "menus")
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    path, other = os.path.join(d, "a.png"), os.path.join(d, "other.png")
    sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, "1600", "900")
    shutil.copy(path, other)
    pic = (1600, 900)
    in_menu = (150, 120)

    def pixel(r, name, at):
        _, _, ch, rows = read_png(r.shot(name))
        return px(rows, ch, *at)

    r = Rig((1200, 800))
    try:
        r.launch(path)
        r.send("move 600 500", settle=0.3)
        plain = pixel(r, "menus-plain.png", in_menu)
        r.send("key r")
        r.drag((900, 500), (1200, 700), pic)
        before = open(path, "rb").read()
        r.send("move 40 22", "down", "up", settle=0.8)
        check(pixel(r, "menus-file.png", in_menu) != plain, "the File menu opens")
        r.send("move 60 96", "down", "up", settle=2.0)
        check(open(path, "rb").read() != before, "File, Save saves")
        check(pixel(r, "menus-after-save.png", in_menu) == plain, "the menu is gone after Save")
        r.close_editor()

        # Tab does nothing to a text being typed: the same keys with and without it give the same picture.
        saved = []
        for keys in (["text ab", "key enter", "text cd"], ["text ab", "key tab", "wait 0.3", "key enter", "text cd"]):
            shutil.copy(other, path)
            r.launch(path)
            r.send("key t")
            r.click((800, 450), pic)
            r.send(*keys, settle=0.3)
            r.send("chord ctrl+s", settle=1.0)
            check(r.wait_log("saved \\d+x\\d+"), "the text is saved")
            saved.append(open(path, "rb").read())
            r.close_editor()
        check(saved[0] == saved[1], "Tab while typing leaves the text and the buttons alone")
    finally:
        r.stop()

    r = Rig((1200, 800))
    try:
        # The real dialog, with an empty home folder so it lists none of the user's files.
        home = os.path.join(d, "home")
        os.makedirs(home)
        fresh = dict(os.environ, HOME=home, XDG_DATA_HOME=f"{home}/data", XDG_CACHE_HOME=f"{home}/cache")
        sh("vdesk", "portal", "--gtk", env=fresh)
        r.launch(path)
        r.send("chord ctrl+o", settle=2.5)
        # The dialog has the right half and the keyboard: a click on the editor gives it back.
        r.send("move 300 700", "down", "up", settle=0.5)
        check(r.running(), "the editor runs beside the dialog")
        r.send("chord ctrl+w", settle=3.0)
        r.shot("menus-chooser-closed.png")
        check(not r.running(), "closing the window ends the editor while the file chooser is open")
    finally:
        r.stop()


def scenario_dialogs():
    """Pictures of every dialog, toast and drawer, dark and light, at 100 % and 125 %, and the keys that answer them."""
    print("== dialogs", flush=True)
    d = os.path.join(WORK, "dialogs")
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    path = os.path.join(d, "a.png")
    pic = (1600, 900)
    for scale in (1.0, 1.25):
        for dark in (True, False):
            tag = f"{'dark' if dark else 'light'}-{int(scale * 100)}"
            shutil.rmtree(os.path.join(WORK, "state"), ignore_errors=True)
            sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, "1600", "900")
            before = open(path, "rb").read()
            rig = Rig((960, 640), scale=scale)
            try:
                r = rig
                sh("vdesk", "portal")
                r.launch(path, dark=dark)
                r.send("key r"); r.drag((100, 500), (300, 650), pic)
                r.send("chord ctrl+q", settle=1.0)
                r.shot(f"close-{tag}.png")
                r.send("key esc", settle=0.5)
                check(r.running() and open(path, "rb").read() == before, f"{tag}: Esc keeps the window and the file")
                r.send("chord ctrl+q", settle=0.8)
                r.send("key tab", settle=0.2)
                r.shot(f"close-{tag}-tab.png")
                r.send("key tab", "key tab", "key tab", settle=0.3)
                r.send("key enter", settle=1.2)
                check(not r.running() and open(path, "rb").read() == before, f"{tag}: Tab goes round the three buttons to Discard")
                r.launch(path, dark=dark)
                r.send("key r"); r.drag((100, 500), (300, 650), pic)
                r.send("chord ctrl+q", settle=0.8)
                r.send("key enter", settle=1.5)
                check(not r.running() and open(path, "rb").read() != before, f"{tag}: Enter saves and closes")

                # Save as: the system's chooser, and a toast. Cancel changes nothing.
                sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, "1600", "900")
                chosen = os.path.join(d, f"chosen-{tag}.png")
                log = f"{RUN}/chooser.log"
                sh("vdesk", "choose", "--cancel")
                r.launch(path, dark=dark)
                r.send("chord ctrl+shift+s", settle=1.5)
                asked = open(log).read().splitlines()[-1] if os.path.exists(log) else ""
                check('"SaveFile"' in asked and '"current_name": "a.png"' in asked and f'"current_folder": "{d}"' in asked,
                      f"{tag}: Save as asks the system chooser, starting at the file")
                check(not os.path.exists(chosen), f"{tag}: a canceled chooser writes nothing")
                sh("vdesk", "choose", chosen)
                r.send("chord ctrl+shift+s", settle=1.5)
                r.shot(f"saved-toast-{tag}.png")
                check(os.path.exists(chosen) and open(path, "rb").read() == before, f"{tag}: Save as writes the chosen file")
                # A file the chooser answers with is replaced: it has asked already.
                r.send("key r"); r.drag((100, 500), (300, 650), pic)
                first = open(chosen, "rb").read()
                r.send("chord ctrl+shift+s", settle=1.5)
                check(open(chosen, "rb").read() != first, f"{tag}: the chosen existing file is replaced")
                r.shot(f"after-replace-{tag}.png")
                r.send("chord ctrl+c", settle=1.0)
                r.shot(f"copied-toast-{tag}.png")
                r.send("chord ctrl+shift+c", settle=4.0)
                r.shot(f"text-toast-{tag}.png")
                r.send("chord ctrl+shift+slash", settle=1.0)
                r.shot(f"keys-{tag}.png")
                r.send("key esc", settle=0.8)
                r.send("move 130 22", "down", "up", settle=0.8)
                r.shot(f"view-menu-{tag}.png")
                r.send("move 150 202", "down", "up", settle=1.0)
                r.shot(f"about-{tag}.png")
                r.send("key esc", settle=0.5)
                r.close_editor()
                r.launch(os.path.join(d, "none.png"), dark=dark, opens=False)
                r.shot(f"cannot-open-{tag}.png")
                r.close_editor()
            finally:
                rig.stop()
        for dark in (True, False):
            tag = f"{'dark' if dark else 'light'}-{int(scale * 100)}"
            rig = Rig((600, 700), scale=scale)
            try:
                sh("python3", "-I", os.path.join(HERE, "editor-fixture.py"), path, "1600", "900")
                rig.launch(path, dark=dark)
                rig.send("key r", settle=0.3)
                rig.shot(f"narrow-{tag}.png")
                rig.send(f"move {600 - 150} 60", "down", "up", settle=0.8)
                rig.shot(f"style-{tag}.png")
                rig.send("key esc", settle=0.8)
                rig.shot(f"style-closed-{tag}.png")
                rig.close_editor()
            finally:
                rig.stop()


def scenario_readme():
    """docs/images/editor.png: marks on the picture in README_SOURCE, the map window of tools/scene.py at 200 %, with
    20 logical pixels around it. Only
    tools/readme-shots.sh runs this."""
    print("== readme", flush=True)
    d = os.path.join(WORK, "readme")
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    path = os.path.join(d, "Fern Lake.png")
    shutil.copy(os.environ["README_SOURCE"], path)
    with open(path, "rb") as f:
        pic = struct.unpack(">II", f.read(24)[16:])
    rig = Rig((1200, 760), scale=2)
    try:
        r = rig
        r.launch(path, profile=os.environ.get("README_PROFILE", "dark"))

        def slide(share):
            """Sets the side panel's only slider."""
            r.send(f"move {round(r.w - 200 + share * 164)} 237", "down", "up", settle=0.3)

        # Points are given in the window's logical pixels; the picture is at 200 % and starts 20 pixels outside it.
        def at(x, y):
            return ((x + 20) * 2, (y + 20) * 2)

        # The four stops of the hike, in order.
        r.send("key n", settle=0.3)
        slide(0.16)
        for stop in ((516, 433), (433, 262), (610, 140), (742, 287)):
            r.click(at(*stop), pic)
        # The last ferry, highlighted; the phone number and the door code, hidden.
        r.send("key h", settle=0.3)
        slide(0.26)
        r.drag(at(14, 388), at(206, 388), pic)
        r.send("key b")
        r.drag(at(102, 464), at(178, 480), pic)
        r.drag(at(102, 486), at(178, 502), pic)
        r.send("key t", settle=0.3)
        slide(0.18)
        # White, the seventh color.
        r.send(f"move {r.w - 147} 170", "down", "up", settle=0.3)
        r.click(at(500, 345), pic)
        r.send("chord shift+s", "text wim", "key space", "text here", "key esc", settle=0.3)
        r.send("key a", settle=0.3)
        slide(0.17)
        r.drag(at(609, 366), at(646, 400), pic)
        r.send("move 20 740", settle=0.3)
        r.shot(os.environ["README_OUT"])
        r.close_editor()
    finally:
        rig.stop()


for name in SCENARIOS:
    globals()["scenario_" + name]()
print("editor-check: " + ("FAILED: " + "; ".join(failures) if failures else "ok"), flush=True)
sys.exit(1 if failures else 0)
