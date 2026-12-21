"""demo-window.py: a GTK 3 notes window with made-up content, for the README screenshots. Run it only inside a
nested compositor."""
import os

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, Gtk

NOTES = [
    ("Spring planting", "Beds, seeds and dates for the garden"),
    ("Frost dates", "Last frost around April 20"),
    ("Compost", "Turn the pile every two weeks"),
    ("Tomatoes", "Start indoors in March"),
    ("Rain barrel", "Fix the overflow hose"),
    ("Seed order", "Beans, kale, two kinds of basil"),
]

BODY = """Spring planting

Beds
  North bed: peas, then beans once the peas finish
  South bed: tomatoes, basil, marigolds between the rows
  Herb pot by the door: parsley, chives, thyme

Dates
  March 3     start tomato and pepper seeds indoors
  April 6     direct-sow peas and spinach
  April 20    last expected frost; harden off seedlings
  May 4       plant tomatoes, basil and beans outside

To do this week
  [x] order seed potatoes
  [x] clear last year's stalks from the south bed
  [ ] mix two bags of compost into the north bed
  [ ] fix the trellis on the east fence
"""

CSS = b"""
window { background: #f6f5f4; }
.sidebar { background: #ebe9e7; }
.sidebar row { padding: 8px 12px; border-radius: 6px; margin: 2px 6px; }
.sidebar row:selected { background: #3a7d5c; color: white; }
.note-title { font-weight: bold; }
.note-sub { font-size: 11px; opacity: 0.7; }
textview, textview text { background: #ffffff; color: #222222; font-family: monospace; font-size: 14px; }
"""


def activate(app):
    provider = Gtk.CssProvider()
    provider.load_from_data(CSS)
    Gtk.StyleContext.add_provider_for_screen(
        Gdk.Screen.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
    window = Gtk.ApplicationWindow(application=app, default_width=int(os.environ.get("DEMO_WIDTH", 1100)), default_height=int(os.environ.get("DEMO_HEIGHT", 680)))
    header = Gtk.HeaderBar(show_close_button=True, title="Garden Notes", subtitle="Spring planting")
    for name in ("list-add-symbolic", "edit-find-symbolic"):
        header.pack_start(Gtk.Button.new_from_icon_name(name, Gtk.IconSize.BUTTON))
    window.set_titlebar(header)
    paned = Gtk.Paned(orientation=Gtk.Orientation.HORIZONTAL, position=280)
    listbox = Gtk.ListBox()
    listbox.get_style_context().add_class("sidebar")
    for title, sub in NOTES:
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        t = Gtk.Label(label=title, xalign=0)
        t.get_style_context().add_class("note-title")
        s = Gtk.Label(label=sub, xalign=0)
        s.get_style_context().add_class("note-sub")
        box.pack_start(t, False, False, 0)
        box.pack_start(s, False, False, 0)
        listbox.add(box)
    listbox.select_row(listbox.get_row_at_index(0))
    paned.pack1(listbox, False, False)
    view = Gtk.TextView(editable=False, cursor_visible=False, left_margin=24, right_margin=24, top_margin=20)
    view.get_buffer().set_text(BODY)
    paned.pack2(view, True, False)
    window.add(paned)
    window.show_all()


app = Gtk.Application(application_id="astrograph.demo.notes")
app.connect("activate", activate)
app.run([])
