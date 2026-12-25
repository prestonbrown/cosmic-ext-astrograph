#!/usr/bin/env python3
"""The menu bar with pointer and keys: every menu that is asked for stays up, and every way to close one works.

usage: tools/menu-check.py [SHOTS_DIR]     needs `cargo build --release -p cosmic-ext-astrograph-editor`; needs vdesk and ImageMagick
env:   N = how many menus to open for each check (60); BIN = another build to check
       NESTED=1 runs in cosmic-comp (COMP, /usr/bin/cosmic-comp) nested in vdesk, where the window does not fill the
       screen. Only there can a click land outside the window.

Whether a menu is up is read from the app's Wayland log: its popup was created and not destroyed since.
The app gets an empty home and a runtime folder of its own. Nothing touches the live desktop or real data.
"""
import os, re, shutil, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
APP_NAME = "astrograph"
BIN = os.environ.get("BIN", f"{REPO}/target/release/cosmic-ext-astrograph-editor")
# The editor's window. It opens a made-up picture, and its socket path leads to no service.
ARGS, APP_ENV = ["picture.png"], {"ASTROGRAPH_SOCKET": "no-service.sock"}
# In the window: two entries of the menu bar, View's About, a spot beside the picture, and a spot off the nested window.
FILE, VIEW, ABOUT = (40, 22), (130, 22), (150, 202)
INSIDE, OUTSIDE = (20, 400), (800, 600)
NESTED_AT = ((184, 90), (732, 480))
NAME = os.environ.setdefault("VDESK_NAME", APP_NAME + "-menus")
for v in ("WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS"):
    os.environ.pop(v, None)

N = int(os.environ.get("N", 60))
NESTED = bool(os.environ.get("NESTED"))
SHOTS = sys.argv[1] if len(sys.argv) > 1 else None
W, H = 1100, 720
# Where the nested compositor puts the window's corner, and the window's size there.
AT, SIZE = NESTED_AT if NESTED else ((0, 0), (W, H))

work = tempfile.mkdtemp(prefix=APP_NAME + "-menus.")
procs = []
failures = []


def check(cond, what):
    print(time.strftime("%H:%M:%S"), ("ok   " if cond else "FAIL ") + what, file=sys.stderr, flush=True)
    if not cond:
        failures.append(what)


def vdesk(*a):
    return subprocess.run(["vdesk", *a], capture_output=True, text=True)


def cleanup():
    if failures:
        print(open(f"{work}/app.log", errors="replace").read()[-2000:], file=sys.stderr)
    for p in reversed(procs):
        p.terminate()
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            p.kill()
    vdesk("stop")
    shutil.rmtree(work, ignore_errors=True)


class Window:
    """A virtual pointer and keyboard in the outer desktop, in the window's own coordinates."""

    def __init__(self, socket):
        self.input = subprocess.Popen([sys.executable, "-I", f"{HERE}/vinput.py", socket, str(W), str(H)],
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        procs.append(self.input)

    def send(self, *commands):
        for c in commands:
            self.input.stdin.write(c + "\n")
            self.input.stdin.flush()
            if self.input.stdout.readline().strip() != "done":
                sys.exit("the virtual pointer stopped")

    def move(self, at):
        self.send(f"move {at[0] + AT[0]} {at[1] + AT[1]}", "wait 0.1")

    def click(self, at):
        # A compositor can send the first motion after a popup with the old position.
        self.move((at[0] + 1, at[1]))
        self.move(at)
        self.send("down", "wait 0.05", "up", "wait 0.3")

    def escape(self):
        self.send("key esc", "wait 0.2")


def popups():
    return re.findall(r"get_popup\(new id xdg_popup|-> xdg_popup[#@]\d+\.destroy|xdg_popup[#@]\d+\.popup_done",
                      open(f"{work}/app.log", errors="replace").read())


def menu_up():
    time.sleep(0.2)
    events = popups()
    return bool(events) and events[-1].startswith("get_popup")


def content(name):
    """A picture of the window below its header."""
    path = f"{SHOTS or work}/{name}.png"
    os.makedirs(os.path.dirname(path), exist_ok=True)
    time.sleep(0.6)
    vdesk("shot", path)
    crop = f"{SIZE[0] - 20}x{SIZE[1] - 80}+{AT[0] + 10}+{AT[1] + 60}"
    subprocess.run(["magick", path, "-crop", crop, "+repage", f"{path}.crop.png"], check=True)
    return f"{path}.crop.png"


def picture(name):
    if SHOTS:
        os.makedirs(SHOTS, exist_ok=True)
        time.sleep(0.5)
        vdesk("shot", f"{SHOTS}/{name}.png")


def differ(a, b):
    out = subprocess.run(["magick", "compare", "-fuzz", "4%", "-metric", "AE", a, b, "null:"], capture_output=True, text=True).stderr
    return float(out.split()[0]) > 2000


def slide(w):
    w.click(FILE)
    missed = 0
    for i in range(N):
        w.move(FILE if i % 2 else VIEW)
        missed += not menu_up()
    check(missed == 0, f"sliding along the open menu bar shows each menu ({missed} of {N} missing)")
    w.click(INSIDE)
    check(not menu_up(), "a click in the window closes the menu")


def choose(w):
    missed = 0
    for _ in range(N):
        w.click(VIEW)
        if menu_up():
            w.click(ABOUT)
            time.sleep(0.3)
        else:
            missed += 1
        w.escape()
        w.escape()
    check(missed == 0, f"a menu opens after an entry was chosen ({missed} of {N} missing)")


def escape(w):
    missed = left = 0
    for i in range(N):
        w.click(FILE if i % 2 else VIEW)
        missed += not menu_up()
        w.escape()
        left += menu_up()
    check(missed == 0, f"a menu opens after Escape closed one ({missed} of {N} missing)")
    check(left == 0, f"Escape closes the menu ({left} of {N} left open)")
    w.click(INSIDE)
    w.click(VIEW)
    picture("menu-open")
    w.click(ABOUT)
    w.move(INSIDE)
    drawer = content("drawer")
    w.click(FILE)
    w.escape()
    w.move(INSIDE)
    after = content("drawer-after-menu")
    check(not menu_up() and not differ(drawer, after), "Escape with a menu open leaves the drawer behind it open")
    w.escape()
    check(differ(after, content("drawer-closed")), "the next Escape closes the drawer")


def outside(w):
    unasked = missed = done = 0
    for i in range(N):
        w.click(FILE if i % 2 else VIEW)
        missed += not menu_up()
        before = popups().count("get_popup(new id xdg_popup")
        w.click(OUTSIDE)
        done += any("popup_done" in e for e in popups()[-2:])
        w.move(VIEW)
        w.move(FILE)
        time.sleep(0.2)
        unasked += popups().count("get_popup(new id xdg_popup") != before
    check(done == N, f"the compositor closes the menu for a click outside the window ({done} of {N})")
    check(missed == 0, f"a menu opens after such a click ({missed} of {N} missing)")
    check(unasked == 0, f"no menu opens by itself under the pointer after such a click ({unasked} of {N})")


def nested(env, outer):
    """Starts cosmic-comp inside vdesk with folders of its own; returns the app's environment for it."""
    env = {**env, "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={work}/none"}
    comp = subprocess.Popen([os.environ.get("COMP", "/usr/bin/cosmic-comp")], stdout=open(f"{work}/comp.log", "w"),
                            env={**env, "WAYLAND_DISPLAY": outer, "COSMIC_BACKEND": "winit"}, stderr=subprocess.STDOUT)
    procs.append(comp)
    for _ in range(100):
        names = [f for f in os.listdir(f"{work}/run") if re.fullmatch(r"wayland-\d+", f)]
        if names:
            time.sleep(2)
            return {**env, "WAYLAND_DISPLAY": names[0], "XDG_CURRENT_DESKTOP": "COSMIC"}
        time.sleep(0.1)
    sys.exit("cosmic-comp did not start: " + open(f"{work}/comp.log").read()[-500:])


def main():
    if not os.access(BIN, os.X_OK):
        sys.exit(f"build first: {BIN} is missing")
    for d in ("home", "config", "data", "cache", "state", "run"):
        os.makedirs(f"{work}/{d}")
    os.chmod(f"{work}/run", 0o700)
    mode = f"{work}/config/cosmic/com.system76.CosmicTheme.Mode/v1"
    os.makedirs(mode)
    open(f"{mode}/is_dark", "w").write("true")
    open(f"{mode}/auto_switch", "w").write("false")
    if vdesk("start", f"{W}x{H}").returncode != 0:
        sys.exit("vdesk did not start")
    run = os.environ["XDG_RUNTIME_DIR"]
    venv = dict(l.split("=", 1) for l in open(f"{run}/vdesk-{NAME}/env").read().splitlines() if "=" in l)
    outer = f"{run}/{venv['WAYLAND_DISPLAY']}"
    w = Window(outer)
    env = {"PATH": os.environ["PATH"], "HOME": f"{work}/home", "XDG_CONFIG_HOME": f"{work}/config",
           "XDG_DATA_HOME": f"{work}/data", "XDG_CACHE_HOME": f"{work}/cache", "XDG_STATE_HOME": f"{work}/state",
           "XDG_RUNTIME_DIR": f"{work}/run", "WAYLAND_DISPLAY": outer, "LANG": "en_US.UTF-8",
           "COSMIC_DISABLE_DIRECT_SCANOUT": "1", "DBUS_SESSION_BUS_ADDRESS": venv["DBUS_SESSION_BUS_ADDRESS"],
           "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={work}/none"}
    if NESTED:
        env = nested(env, outer)
    subprocess.run([sys.executable, "-I", f"{HERE}/editor-fixture.py", f"{work}/picture.png", "1600", "900"], check=True)
    app = subprocess.Popen([BIN, *ARGS], env={**env, **APP_ENV, "WAYLAND_DEBUG": "1"}, cwd=work,
                           stdout=open(f"{work}/app.log", "w"), stderr=subprocess.STDOUT)
    procs.append(app)
    time.sleep(6)
    if app.poll() is not None:
        sys.exit("the app did not stay up: " + open(f"{work}/app.log", errors="replace").read()[-1500:])
    w.move(INSIDE)
    picture("start")
    if os.environ.get("PROBE"):
        for at in (FILE, VIEW):
            w.click(at)
            picture(f"probe-{at[0]}")
            w.click(INSIDE)
        return
    slide(w)
    choose(w)
    escape(w)
    if NESTED:
        outside(w)
    check(app.poll() is None, "the app is still up")


if __name__ == "__main__":
    try:
        main()
    finally:
        cleanup()
    if failures:
        print(f"{len(failures)} check(s) failed", file=sys.stderr)
        sys.exit(1)
    print("menu-check: ok", file=sys.stderr)
