"""Synthetic input for the nested cosmic-comp, sent to the OUTER virtual desktop (vdesk's sway), never the live one.

usage: vinput.py OUTER_SOCKET W H [--listen PATH]
  W and H: the outer output's size, the extent of absolute pointer moves.
  Without --listen, commands come from stdin. With it, they come from clients of the Unix socket PATH, one at a
  time. Start it in listen mode BEFORE the nested compositor: the nested compositor reads the keymap when it
  first sees a keyboard, so the virtual keyboard and its keymap must already exist.
Commands, one per line; each is answered with "done" once it has been sent:
  move X Y            absolute pointer position in outer pixels
  down | up           left button
  rightclick          press and release the right button
  press KEY | release KEY | key KEY | chord K+K   keys by name (see KEYS)
  text abc            letters and digits as key presses
  scroll N            N wheel notches down (negative: up)
  wait SECONDS
"""
import ctypes, os, socket, struct, sys, time

path, W, H = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
listen = sys.argv[5] if len(sys.argv) > 5 and sys.argv[4] == "--listen" else None
live = f"/run/user/{os.getuid()}/{os.environ.get('LIVE_WAYLAND', 'wayland-1')}"
assert os.path.realpath(path) != os.path.realpath(live), "refusing the live session"

x = ctypes.CDLL("libxkbcommon.so.0")
for f in ("xkb_context_new", "xkb_keymap_new_from_names"):
    getattr(x, f).restype = ctypes.c_void_p
x.xkb_keymap_get_as_string.restype = ctypes.c_char_p


class Names(ctypes.Structure):
    _fields_ = [(n, ctypes.c_char_p) for n in "rules model layout variant options".split()]


km = x.xkb_keymap_new_from_names(ctypes.c_void_p(x.xkb_context_new(0)), ctypes.byref(Names(b"evdev", b"pc105", b"us", b"", b"")), 0)
keymap_text = x.xkb_keymap_get_as_string(ctypes.c_void_p(km), 1) + b"\0"

s = socket.socket(socket.AF_UNIX)
s.connect(path)


def explain():
    """The compositor's last words, if it sent a protocol error."""
    try:
        data = s.recv(65536)
    except OSError:
        return
    while len(data) >= 8:
        o, op, n = struct.unpack("<IHH", data[:8])
        if o == 1 and op == 0:
            obj, code, ln = struct.unpack("<III", data[8:20])
            sys.stderr.write(f"protocol error on object {obj}, code {code}: {data[20:20 + ln - 1].decode()}\n")
        data = data[n:]


def req(o, op, body=b"", fds=()):
    m = struct.pack("<IHH", o, op, 8 + len(body)) + body
    try:
        socket.send_fds(s, [m], list(fds)) if fds else s.sendall(m)
    except BrokenPipeError:
        explain()
        raise


def string(t):
    b = t.encode() + b"\0"
    return struct.pack("<I", len(b)) + b + b"\0" * (-len(b) % 4)


req(1, 1, struct.pack("<I", 2))   # get_registry -> 2
req(1, 0, struct.pack("<I", 3))   # sync -> 3
buf, globals_, done = b"", {}, False
while not done:
    buf += s.recv(65536)
    while len(buf) >= 8:
        o, op, n = struct.unpack("<IHH", buf[:8])
        if len(buf) < n:
            break
        body, buf = buf[8:n], buf[n:]
        if o == 2 and op == 0:
            name, ln = struct.unpack("<II", body[:8])
            globals_[body[8:8 + ln - 1].decode()] = name
        if o == 3:
            done = True


def bind(iface, version, new_id):
    req(2, 0, struct.pack("<I", globals_[iface]) + string(iface) + struct.pack("<II", version, new_id))


bind("wl_seat", 1, 4)
bind("zwp_virtual_keyboard_manager_v1", 1, 5)
bind("zwlr_virtual_pointer_manager_v1", 1, 6)
req(5, 0, struct.pack("<II", 4, 7))            # create_virtual_keyboard(seat, id 7)
req(6, 0, struct.pack("<II", 4, 8))            # create_virtual_pointer(seat, id 8)
fd = os.memfd_create("keymap")
os.write(fd, keymap_text)
req(7, 0, struct.pack("<II", 1, len(keymap_text)), [fd])   # keymap(format, size)

CODES = {"esc": 1, "enter": 28, "space": 57, "ctrl": 29, "alt": 56, "shift": 42, "tab": 15, "super": 125,
         "down": 108, "up": 103, "left": 105, "right": 106, "v": 47, "backspace": 14, "delete": 111, "home": 102, "end": 107, "period": 52,
         "slash": 53, "f1": 59, "f6": 64}
for row, start in (("1234567890", 2), ("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)):
    for i, c in enumerate(row):
        CODES[c] = start + i
t0 = time.time()


def ms():
    return int((time.time() - t0) * 1000)


MODS = {"shift": 1, "ctrl": 4, "alt": 8, "super": 64}
held = 0


def key(name, down):
    """Sends the key and, for a modifier, the modifier state: apps read Ctrl and Shift from that, not from keys."""
    global held
    req(7, 1, struct.pack("<III", ms(), CODES[name], 1 if down else 0))
    if name in MODS:
        held = held | MODS[name] if down else held & ~MODS[name]
        req(7, 2, struct.pack("<IIII", held, 0, 0, 0))
    time.sleep(0.012)


def handle(line, out):
    cmd, _, arg = line.strip().partition(" ")
    if cmd == "wait":
        time.sleep(float(arg))
    elif cmd == "move":
        px, py = (int(float(v)) for v in arg.split())
        req(8, 1, struct.pack("<IIIII", ms(), px, py, W, H))
        req(8, 4)
    elif cmd in ("down", "up"):
        req(8, 2, struct.pack("<III", ms(), 0x110, 1 if cmd == "down" else 0))
        req(8, 4)
    elif cmd == "rightclick":
        req(8, 2, struct.pack("<III", ms(), 0x111, 1))
        req(8, 4)
        time.sleep(0.06)
        req(8, 2, struct.pack("<III", ms(), 0x111, 0))
        req(8, 4)
    elif cmd == "scroll":
        notches = int(arg)
        value = notches * 15 * 256   # wl_fixed_t: 15 per notch
        req(8, 5, struct.pack("<I", 0))                       # axis_source: wheel
        req(8, 3, struct.pack("<IIi", ms(), 0, value))        # axis: vertical
        req(8, 7, struct.pack("<IIii", ms(), 0, value, notches))   # axis_discrete
        req(8, 4)
    elif cmd == "press":
        key(arg, True)
    elif cmd == "release":
        key(arg, False)
    elif cmd == "key":
        key(arg, True)
        key(arg, False)
    elif cmd == "chord":
        names = arg.split("+")
        for n in names:
            key(n, True)
        for n in reversed(names):
            key(n, False)
    elif cmd == "text":
        for c in arg:
            key(c, True)
            key(c, False)
    out.write("done\n")
    out.flush()


time.sleep(0.3)
if listen:
    if os.path.exists(listen):
        os.unlink(listen)
    server = socket.socket(socket.AF_UNIX)
    server.bind(listen)
    server.listen(1)
    while True:
        conn, _ = server.accept()
        with conn, conn.makefile("rw") as f:
            for line in f:
                handle(line, f)
else:
    for line in sys.stdin:
        handle(line, sys.stdout)
