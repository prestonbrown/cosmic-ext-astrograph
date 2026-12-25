"""scene.py: the made-up desktop of the README screenshots. Everything in it is drawn here.

    scene.py wallpaper FILE.png WIDTH HEIGHT    hills at dusk
    scene.py map                                a GTK 3 window: a hike around a lake, with its map and stops
    scene.py list                               a GTK 3 window: the packing list for the same hike

Run the windows only inside a nested compositor. SCENE_WIDTH and SCENE_HEIGHT set a window's size."""
import math
import os
import sys

import cairo
import numpy as np

FONT = "Open Sans"


def noise(w, h, cells, seed):
    """Smooth noise from 0 to 1, about `cells` bumps across."""
    rng = np.random.default_rng(seed)
    rows = max(2, round(cells * h / w))
    grid = rng.random((rows + 2, cells + 2))
    x = np.linspace(0, cells, w, endpoint=False)
    y = np.linspace(0, rows, h, endpoint=False)
    xi, yi = x.astype(int), y.astype(int)
    fx, fy = x - xi, y - yi
    fx, fy = fx * fx * (3 - 2 * fx), (fy * fy * (3 - 2 * fy))[:, None]
    top = grid[yi][:, xi] * (1 - fx) + grid[yi][:, xi + 1] * fx
    low = grid[yi + 1][:, xi] * (1 - fx) + grid[yi + 1][:, xi + 1] * fx
    return top * (1 - fy) + low * fy


def surface(rgb):
    """A cairo surface of an h x w x 3 array of colors from 0 to 1."""
    h, w, _ = rgb.shape
    data = np.zeros((h, w, 4), np.uint8)
    data[..., :3] = (np.clip(rgb, 0, 1) * 255 + 0.5).astype(np.uint8)[..., ::-1]
    data[..., 3] = 255
    return cairo.ImageSurface.create_for_data(bytearray(data.tobytes()), cairo.FORMAT_RGB24, w, h, w * 4)


def ramp(t, stops):
    """Colors along `stops`, (position, "#rrggbb") from 0 to 1, for an array of positions."""
    at = [s[0] for s in stops]
    rgb = [[int(s[1][i:i + 2], 16) / 255 for i in (1, 3, 5)] for s in stops]
    return np.stack([np.interp(t, at, [c[i] for c in rgb]) for i in range(3)], -1)


def wallpaper(path, w, h):
    y = np.linspace(0, 1, h)[:, None] * np.ones((1, w))
    x = np.ones((h, 1)) * np.linspace(0, 1, w)
    glow = np.exp(-(((x - 0.7) / 0.42) ** 2 + ((y - 0.56) / 0.3) ** 2))
    pic = ramp(np.clip(y / 0.62, 0, 1),
               [(0, "#1d2b53"), (0.4, "#4a4a86"), (0.72, "#a8688f"), (1, "#f0a078")])
    pic += glow[..., None] * np.array([0.20, 0.12, 0.02])
    # Ranges of hills, far to near: height of the crest, how rough, and the color.
    ranges = [(0.54, 0.10, 5, "#9a6a94"), (0.62, 0.12, 6, "#6c5587"), (0.71, 0.13, 5, "#46437a"),
              (0.80, 0.13, 4, "#2b3163"), (0.90, 0.12, 4, "#182046")]
    for n, (level, rough, cells, color) in enumerate(ranges):
        line = noise(w, 2, cells, 40 + n)[0] * 0.7 + noise(w, 2, cells * 3, 60 + n)[0] * 0.22 \
            + noise(w, 2, cells * 11, 80 + n)[0] * 0.05
        crest = (level + rough * (0.5 - line)) * h
        rows = np.arange(h)[:, None]
        cover = np.clip(rows - crest + 0.5, 0, 1)[..., None]
        flat = np.array([int(color[i:i + 2], 16) / 255 for i in (1, 3, 5)])
        # Mist gathers toward the foot of each range.
        depth = np.clip((rows - crest) / (0.22 * h), 0, 1)[..., None]
        mist = np.array([0.80, 0.55, 0.60]) if n < 3 else flat
        pic = pic * (1 - cover) + cover * (flat * (1 - 0.22 * depth) + mist * 0.22 * depth)
    # A pattern finer than one step of color keeps the sky free of bands, and packs better than noise.
    order = np.array([[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]]) / 16 - 0.47
    pic += np.tile(order, (h // 4 + 1, w // 4 + 1))[:h, :w, None] / 255
    surface(pic).write_to_png(path)


LAKE_LEVEL = 0.30
# The path, as parts of the map's width and height.
TRAIL = [(0.36, 0.80), (0.24, 0.73), (0.17, 0.60), (0.20, 0.45), (0.30, 0.33), (0.41, 0.25), (0.54, 0.20),
         (0.66, 0.25), (0.74, 0.36), (0.79, 0.50), (0.76, 0.65), (0.66, 0.77), (0.52, 0.835), (0.36, 0.80)]


def heights(w, h):
    y = np.linspace(0, 1, h)[:, None] * np.ones((1, w))
    x = np.ones((h, 1)) * np.linspace(0, 1, w)

    def hill(cx, cy, rx, ry, top):
        return top * np.exp(-(((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2))

    z = 0.42 + hill(0.60, 0.02, 0.20, 0.20, 0.42) + hill(0.95, 0.25, 0.18, 0.24, 0.40) \
        + hill(0.08, 0.18, 0.20, 0.24, 0.30) + hill(0.95, 0.92, 0.20, 0.20, 0.26) + hill(0.04, 0.88, 0.16, 0.18, 0.18)
    z += (noise(w, h, 5, 3) - 0.5) * 0.16 + (noise(w, h, 11, 4) - 0.5) * 0.07 + (noise(w, h, 24, 5) - 0.5) * 0.022
    z -= hill(0.45, 0.55, 0.23, 0.19, 0.36) + hill(0.60, 0.50, 0.13, 0.17, 0.20) + hill(0.36, 0.66, 0.12, 0.10, 0.10)
    return z


def terrain(w, h):
    """The shaded map without paths or names, `w` x `h` real pixels."""
    z = heights(w, h)
    gy, gx = np.gradient(z)
    # Lit from the top left, whatever the resolution.
    light = 1 / np.sqrt(1 + (gx * w * 0.55) ** 2 + (gy * w * 0.55) ** 2)
    shade = (light * (1 + (gx + gy) * w * 0.42)).clip(0.35, 1.5)
    land = ramp(z, [(0.28, "#c9dcb4"), (0.42, "#b5cf9f"), (0.55, "#d3d8b0"), (0.68, "#e2d0a6"),
                    (0.80, "#d9bd93"), (0.95, "#f3ece2")])
    land = land * (0.62 + 0.36 * shade)[..., None]
    # Contour lines every 0.03, a heavier one every fifth; each about a pixel wide whatever the slope.
    slope = np.sqrt(gx ** 2 + gy ** 2) + 1e-9
    for step, wide, dark in ((0.03, 0.8, 0.16), (0.15, 1.4, 0.26)):
        away = np.abs((z / step + 0.5) % 1 - 0.5) * step / slope
        line = np.clip(wide - away + 0.5, 0, 1) * dark
        land = land * (1 - line[..., None]) + np.array([0.45, 0.30, 0.15]) * line[..., None]
    water = ramp(z, [(0.05, "#4f9fc9"), (0.24, "#79bfdc"), (0.295, "#a9d9e8")])
    shore = np.clip((LAKE_LEVEL - z) / slope + 0.5, 0, 1)[..., None]
    pic = land * (1 - shore) + water * shore
    edge = np.clip(2.2 - np.abs(z - LAKE_LEVEL) / slope, 0, 1)[..., None] * 0.55
    return surface(pic * (1 - edge) + np.array([0.25, 0.52, 0.68]) * edge)


def smooth_path(cr, points):
    """A curve through every point."""
    cr.move_to(*points[0])
    n = len(points)
    closed = points[0] == points[-1]
    for i in range(n - 1):
        a = points[i - 1] if i else (points[-2] if closed else points[0])
        b, c = points[i], points[i + 1]
        d = points[i + 2] if i + 2 < n else (points[1] if closed else points[-1])
        cr.curve_to(b[0] + (c[0] - a[0]) / 6, b[1] + (c[1] - a[1]) / 6,
                    c[0] - (d[0] - b[0]) / 6, c[1] - (d[1] - b[1]) / 6, *c)


def halo_text(cr, x, y, text, size, color, slant=cairo.FONT_SLANT_NORMAL, weight=cairo.FONT_WEIGHT_BOLD):
    """`text` centered on `x` with a pale outline, so it reads over the terrain."""
    cr.select_font_face(FONT, slant, weight)
    cr.set_font_size(size)
    cr.move_to(x - cr.text_extents(text).x_advance / 2, y)
    cr.text_path(text)
    cr.set_line_join(cairo.LINE_JOIN_ROUND)
    cr.set_source_rgba(1, 1, 1, 0.75)
    cr.set_line_width(3)
    cr.stroke_preserve()
    cr.set_source_rgb(*color)
    cr.fill()


def draw_map(cr, w, h, ground):
    gw, gh = ground.get_width(), ground.get_height()
    cr.save()
    cr.scale(w / gw, h / gh)
    cr.set_source_surface(ground, 0, 0)
    cr.paint()
    cr.restore()
    points = [(px * w, py * h) for px, py in TRAIL]
    cr.set_line_cap(cairo.LINE_CAP_ROUND)
    cr.set_line_join(cairo.LINE_JOIN_ROUND)
    smooth_path(cr, points)
    cr.set_source_rgba(1, 1, 1, 0.9)
    cr.set_line_width(6)
    cr.stroke_preserve()
    cr.set_source_rgb(0.80, 0.27, 0.16)
    cr.set_line_width(3)
    cr.set_dash([8, 6])
    cr.stroke()
    cr.set_dash([])
    blue, green, brown = (0.13, 0.36, 0.50), (0.16, 0.33, 0.20), (0.36, 0.24, 0.14)
    cr.select_font_face(FONT, cairo.FONT_SLANT_ITALIC, cairo.FONT_WEIGHT_BOLD)
    cr.set_font_size(21)
    cr.set_source_rgb(*blue)
    text = "Fern Lake"
    cr.move_to(0.475 * w - cr.text_extents(text).x_advance / 2, 0.57 * h)
    cr.show_text(text)
    for x, y, name, color in ((0.36, 0.875, "Ferry dock", green), (0.095, 0.455, "Heron Point", green),
                              (0.60, 0.145, "Cedar Ridge", brown), (0.885, 0.57, "Mill Creek", green)):
        halo_text(cr, x * w, y * h, name, 13, color)
    halo_text(cr, 0.60 * w, 0.145 * h + 14, "812 m", 11, brown, weight=cairo.FONT_WEIGHT_NORMAL)
    for x, y in ((0.36, 0.80), (0.20, 0.45), (0.54, 0.20), (0.79, 0.50)):
        cr.arc(x * w, y * h, 6.5, 0, 2 * math.pi)
        cr.set_source_rgb(1, 1, 1)
        cr.fill_preserve()
        cr.set_source_rgb(0.80, 0.27, 0.16)
        cr.set_line_width(3)
        cr.stroke()
    # The scale bar.
    x, y = w - 118, h - 18
    cr.set_source_rgb(0.2, 0.24, 0.2)
    cr.set_line_width(2)
    cr.move_to(x, y - 5)
    cr.line_to(x, y)
    cr.line_to(x + 96, y)
    cr.line_to(x + 96, y - 5)
    cr.stroke()
    halo_text(cr, x + 48, y - 6, "1 km", 11, (0.2, 0.24, 0.2), weight=cairo.FONT_WEIGHT_NORMAL)


def draw_climb(cr, w, h):
    """The height along the path as a filled curve."""
    x = np.linspace(0, 1, 120)
    y = 0.16 + 0.68 * np.exp(-((x - 0.46) / 0.13) ** 2) + 0.22 * np.exp(-((x - 0.2) / 0.08) ** 2) \
        + 0.30 * np.exp(-((x - 0.72) / 0.09) ** 2) + 0.02 * np.sin(x * 40)
    cr.move_to(0, h)
    for a, b in zip(x, y):
        cr.line_to(a * w, h - b * (h - 4))
    cr.line_to(w, h)
    cr.close_path()
    fade = cairo.LinearGradient(0, 0, 0, h)
    fade.add_color_stop_rgba(0, 0.18, 0.49, 0.36, 0.55)
    fade.add_color_stop_rgba(1, 0.18, 0.49, 0.36, 0.10)
    cr.set_source(fade)
    cr.fill()
    for i, (a, b) in enumerate(zip(x, y)):
        (cr.line_to if i else cr.move_to)(a * w, h - b * (h - 4))
    cr.set_source_rgb(0.18, 0.49, 0.36)
    cr.set_line_width(2)
    cr.stroke()


CSS = b"""
* { font-family: "Open Sans"; }
window, .side { background: #fbfaf7; color: #26302a; }
headerbar { background: #f0eee8; border-bottom: 1px solid #dcd8ce; box-shadow: none; min-height: 40px; }
headerbar .title { color: #26302a; font-weight: bold; }
.big { font-size: 21px; font-weight: bold; }
.soft { color: #6b756d; font-size: 13px; }
.stop { font-size: 14px; font-weight: bold; }
.time { font-size: 13px; color: #2e7d5c; font-weight: bold; }
.card { background: #f0eee8; border-radius: 10px; padding: 10px 12px; }
.key { color: #6b756d; font-size: 13px; }
.value { font-size: 13px; font-weight: bold; }
check { min-width: 18px; min-height: 18px; border-radius: 5px; }
check:checked { background: #2e7d5c; border-color: #2e7d5c; color: white; }
.item { font-size: 15px; }
.done { color: #8b948d; }
"""


def window(kind):
    import gi
    gi.require_version("Gdk", "3.0")
    gi.require_version("Gtk", "3.0")
    from gi.repository import Gdk, Gtk

    def label(text, cls, **kw):
        out = Gtk.Label(label=text, xalign=kw.pop("xalign", 0), **kw)
        out.get_style_context().add_class(cls)
        return out

    def column(spacing, *children):
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=spacing)
        for c in children:
            box.pack_start(c, False, False, 0)
        return box

    def map_page():
        rows = []
        for when, place, note in (("9:30 AM", "Ferry dock", "Tickets at the kiosk"),
                                  ("10:45 AM", "Heron Point", "Bird hide, bring the binoculars"),
                                  ("12:15 PM", "Cedar Ridge", "Lunch at the shelter"),
                                  ("2:30 PM", "Mill Creek", "Refill water"),
                                  ("4:15 PM", "Last ferry back", "The next one is on Sunday")):
            time = label(when, "time", width_request=70, valign=Gtk.Align.START)
            row = Gtk.Box(spacing=8)
            row.pack_start(time, False, False, 0)
            row.pack_start(column(0, label(place, "stop"), label(note, "soft")), True, True, 0)
            rows.append(row)
        climb = Gtk.DrawingArea(height_request=52)
        climb.connect("draw", lambda a, cr: draw_climb(cr, a.get_allocated_width(), a.get_allocated_height()))
        grid = Gtk.Grid(column_spacing=12, row_spacing=4)
        for i, (k, v) in enumerate((("Cabin", "No. 7, lake side"), ("Phone", "+1 555 0142"),
                                    ("Door code", "4820 71"))):
            grid.attach(label(k, "key"), 0, i, 1, 1)
            grid.attach(label(v, "value"), 1, i, 1, 1)
        card = column(0, grid)
        card.get_style_context().add_class("card")
        side = column(14, column(2, label("Fern Lake loop", "big"),
                                 label("Saturday \u00b7 9.4 km \u00b7 410 m up", "soft")),
                      climb, column(9, *rows), card)
        side.get_style_context().add_class("side")
        side.set_size_request(292, -1)
        for edge in ("start", "end", "top", "bottom"):
            getattr(side, f"set_margin_{edge}")(18)
        area = Gtk.DrawingArea()
        ground = {}

        def draw(a, cr):
            w, h, s = a.get_allocated_width(), a.get_allocated_height(), a.get_scale_factor()
            if (w, h, s) not in ground:
                ground.clear()
                ground[(w, h, s)] = terrain(w * s, h * s)
            draw_map(cr, w, h, ground[(w, h, s)])

        area.connect("draw", draw)
        page = Gtk.Box()
        page.pack_start(side, False, False, 0)
        page.pack_start(area, True, True, 0)
        return "Trails", page, (960, 580)

    def list_page():
        items = [("Map and compass", True), ("Water, two bottles", True), ("Rain jacket", True),
                 ("Binoculars", False), ("Sandwiches and apples", False), ("Thermos with tea", False),
                 ("First aid kit", False), ("Sun hat", False), ("Ferry tickets", False)]
        rows = []
        for text, done in items:
            check = Gtk.CheckButton(label="  " + text, active=done)
            check.get_style_context().add_class("item")
            if done:
                check.get_style_context().add_class("done")
            rows.append(check)
        page = column(18, column(2, label("Fern Lake loop", "big"), label("3 of 9 packed", "soft")), column(11, *rows))
        for edge in ("start", "end", "top", "bottom"):
            getattr(page, f"set_margin_{edge}")(24)
        return "Packing list", page, (960, 580)

    def activate(app):
        provider = Gtk.CssProvider()
        provider.load_from_data(CSS)
        Gtk.StyleContext.add_provider_for_screen(Gdk.Screen.get_default(), provider,
                                                 Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        title, page, (w, h) = {"map": map_page, "list": list_page}[kind]()
        win = Gtk.ApplicationWindow(application=app, default_width=int(os.environ.get("SCENE_WIDTH", w)),
                                    default_height=int(os.environ.get("SCENE_HEIGHT", h)))
        win.set_titlebar(Gtk.HeaderBar(show_close_button=True, title=title))
        win.add(page)
        win.connect_after("draw", lambda *_: print("drawn", flush=True))
        win.show_all()

    app = Gtk.Application(application_id=f"astrograph.demo.{kind}")
    app.connect("activate", activate)
    app.run([])


if __name__ == "__main__":
    if sys.argv[1:2] == ["wallpaper"]:
        wallpaper(sys.argv[2], int(sys.argv[3]), int(sys.argv[4]))
    elif sys.argv[1:] in (["map"], ["list"]):
        window(sys.argv[1])
    else:
        sys.exit(__doc__)
