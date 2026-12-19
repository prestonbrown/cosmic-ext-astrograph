"""menu.py: a GTK 3 window with a context menu on right click, for the overlay's open-menu test. Run it only
inside a nested compositor."""
import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, Gio, Gtk


def activate(app):
    window = Gtk.ApplicationWindow(application=app, title="menu", default_width=900, default_height=600)
    model = Gio.Menu()
    for i in range(6):
        model.append(f"menu item {i}", "app.none")
    box = Gtk.EventBox()
    window.add(box)
    menu = Gtk.Menu.new_from_model(model)
    menu.attach_to_widget(window, None)
    box.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
    box.connect("button-press-event", lambda _w, ev: ev.button == 3 and menu.popup_at_pointer(ev))
    menu.connect("hide", lambda *_: print("menu closed", flush=True))
    window.show_all()


app = Gtk.Application(application_id="astrograph.overlay.menu")
action = Gio.SimpleAction.new("none", None)
app.add_action(action)
app.connect("activate", activate)
app.run([])
