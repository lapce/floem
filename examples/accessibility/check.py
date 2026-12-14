"""Reads the accessibility example over AT-SPI and exits 0 when every step sees what it expects.

Usage, from the workspace root:

    cargo build -p accessibility
    xvfb-run -a dbus-run-session -- python3 examples/accessibility/check.py target/debug/accessibility

Needs Python's gi with Atspi 2 and xdotool.
"""

import subprocess
import sys
import threading
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib  # noqa: E402

TITLE = "Accessibility check"
WINDOW_POSITION = (120, 90)
BUTTON_BOUNDS = (24, 24, 160, 60)
# The scroll sits at (220, 24) and is scrolled down 60; its button is 100 down its content.
SCROLLED_BUTTON_BOUNDS = (220, 64, 120, 30)
FRAMES = [0]
TICKS = [0]


def read_counts(stdout):
    for line in stdout:
        if line.startswith("frame "):
            FRAMES[0] = int(line.split()[1])
        elif line.startswith("tick "):
            TICKS[0] = int(line.split()[1])


def set_accessibility(enabled):
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    bus.call_sync(
        "org.a11y.Bus",
        "/org/a11y/bus",
        "org.freedesktop.DBus.Properties",
        "Set",
        GLib.Variant("(ssv)", ("org.a11y.Status", "IsEnabled", GLib.Variant("b", enabled))),
        None,
        Gio.DBusCallFlags.NONE,
        -1,
        None,
    )


def wait_for(what, find, timeout=10.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        found = find()
        if found:
            return found
        time.sleep(0.1)
    raise SystemExit(f"failed: {what} within {timeout} s")


def descendants(node):
    for i in range(node.get_child_count()):
        child = node.get_child_at_index(i)
        if child is None:
            continue
        yield child
        yield from descendants(child)


def main_window():
    desktop = Atspi.get_desktop(0)
    for i in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(i)
        if app is None:
            continue
        for j in range(app.get_child_count()):
            window = app.get_child_at_index(j)
            if window is not None and window.get_name() == TITLE:
                return window
    return None


def find(window, role, name=None):
    for node in descendants(window):
        if node.get_role() == role and (name is None or node.get_name() == name):
            return node
    return None


def has_state(node, state):
    return node.get_state_set().contains(state)


def focused(window):
    return [node for node in descendants(window) if has_state(node, Atspi.StateType.FOCUSED)]


def tick(window):
    for node in descendants(window):
        name = node.get_name() or ""
        if node.get_role() == Atspi.Role.LABEL and name.startswith("tick "):
            return int(name.split()[1])
    return None


def screen_extents(node):
    extents = Atspi.Component.get_extents(node, Atspi.CoordType.SCREEN)
    return (extents.x, extents.y, extents.width, extents.height)


def expect_extents(name, node, bounds):
    x, y, w, h = bounds
    expected = (WINDOW_POSITION[0] + x, WINDOW_POSITION[1] + y, w, h)
    actual = screen_extents(node)
    print(f"{name} screen extents {actual}, expected {expected}")
    if actual != expected:
        raise SystemExit(f"failed: the {name}'s screen extents are not the window position plus its bounds")


def xdotool(*args):
    return subprocess.run(["xdotool", *args], check=True, capture_output=True, text=True).stdout


def x_window(title):
    return xdotool("search", "--name", f"^{title}$").split()[0]


def run(app_path):
    set_accessibility(False)
    app = subprocess.Popen([app_path], stdout=subprocess.PIPE, text=True)
    threading.Thread(target=read_counts, args=(app.stdout,), daemon=True).start()
    try:
        # Up and idle before accessibility is switched on, so the tree must come without a paint.
        time.sleep(2)
        if app.poll() is not None:
            raise SystemExit(f"failed: the app exited with {app.returncode}")
        set_accessibility(True)
        Atspi.init()

        window = wait_for(f"a window titled {TITLE!r} on the AT-SPI bus", main_window)
        print(f"window: {window.get_name()!r}, with no input after accessibility was switched on")

        button = wait_for("a push button named 'Press'", lambda: find(window, Atspi.Role.PUSH_BUTTON, "Press"))
        checkbox = find(window, Atspi.Role.CHECK_BOX, "Agree")
        slider = find(window, Atspi.Role.SLIDER, "Volume")
        if checkbox is None or slider is None:
            raise SystemExit("failed: no 'Agree' check box or 'Volume' slider")
        checked = has_state(checkbox, Atspi.StateType.CHECKED)
        value = Atspi.Value.get_current_value(slider)
        print(f"button found; check box checked: {checked}; slider value: {value}")
        if not checked or value != 40:
            raise SystemExit("failed: the check box should read checked and the slider 40")

        Atspi.Action.do_action(button, 0)
        wait_for("'presses 1' after invoking the button", lambda: find(window, Atspi.Role.LABEL, "presses 1"))
        print("invoking the button's action ran its handler: 'presses 1'")
        Atspi.Action.do_action(checkbox, 0)
        wait_for(
            "the check box unchecked after its click",
            lambda: not has_state(checkbox, Atspi.StateType.CHECKED),
        )
        print("the check box reads unchecked after its click")

        main = x_window(TITLE)
        xdotool("windowfocus", "--sync", main)
        first = wait_for("a focused node with the window focused", lambda: focused(window))
        print(f"focused with the window focused: {[n.get_name() for n in first]}")
        if [n.get_name() for n in first] != ["Press"]:
            raise SystemExit("failed: the button should read as focused")
        xdotool("key", "--window", main, "space")
        wait_for(
            "'presses 2' after Space on the focused button, with no focus change or action",
            lambda: find(window, Atspi.Role.LABEL, "presses 2"),
        )
        print("Space on the focused button ran its handler: 'presses 2'")
        xdotool("key", "--window", main, "Tab")
        moved = wait_for(
            "focus to move on Tab",
            lambda: [n for n in focused(window) if n.get_name() != "Press"],
        )
        print(f"focused after Tab: {[(n.get_role_name(), n.get_name()) for n in moved]}")
        if any(n.get_name() == "Press" for n in focused(window)):
            raise SystemExit("failed: the button still reads as focused after Tab")
        path = []
        for _ in range(6):
            xdotool("key", "--window", main, "Tab")
            time.sleep(0.3)
            path.append([(n.get_role_name(), n.get_name()) for n in focused(window)])
            if path[-1] == [("panel", "First plain")]:
                break
        print(f"Tab path: {path}")
        if path[-1] != [("panel", "First plain")]:
            raise SystemExit("failed: Tab did not reach 'First plain'")
        xdotool("key", "--window", main, "Tab")
        wait_for("focus on 'Second plain'", lambda: [n.get_name() for n in focused(window)] == ["Second plain"])
        print("focus moved between two views with no focus styling reads on the second")

        xdotool("windowfocus", "--sync", x_window("Elsewhere"))
        wait_for("no focused node once the window lost focus", lambda: not focused(window))
        print("with focus in the other window, no node reads as focused")

        expect_extents("button", button, BUTTON_BOUNDS)
        scrolled = find(window, Atspi.Role.PUSH_BUTTON, "Scrolled")
        if scrolled is None:
            raise SystemExit("failed: no push button named 'Scrolled'")
        expect_extents("scrolled button", scrolled, SCROLLED_BUTTON_BOUNDS)

        # Idle: nothing repaints, so a tick that reaches the tree came with no frame.
        time.sleep(1.5)
        frames, first_tick = FRAMES[0], tick(window)
        for _ in range(2):
            set_tick = TICKS[0]
            wait_for(f"the app to set tick {set_tick + 1}", lambda: TICKS[0] > set_tick, timeout=2.0)
            set_tick = TICKS[0]
            wait_for(f"tick {set_tick} in the tree within 0.5 s of being set", lambda: tick(window) == set_tick, timeout=0.5)
        print(f"tick {first_tick} became {tick(window)} with the frame count at {frames}, now {FRAMES[0]}")
        if FRAMES[0] != frames:
            raise SystemExit("failed: the window painted while only the tick changed")

        off_tick = tick(window)
        set_accessibility(False)
        time.sleep(2.5)
        set_accessibility(True)
        window = wait_for(f"a window titled {TITLE!r} again after reactivation", main_window)
        wait_for("the 'Press' button again", lambda: find(window, Atspi.Role.PUSH_BUTTON, "Press"))
        for name in ("Agree", "Volume", "First plain", "Second plain", "Scrolled"):
            if not any(node.get_name() == name for node in descendants(window)):
                raise SystemExit(f"failed: no {name!r} node after reactivation")
        wait_for(
            f"a tick past {off_tick} after reactivation, changed while accessibility was off",
            lambda: (tick(window) or 0) >= (off_tick or 0) + 2,
            timeout=3.0,
        )
        print(f"after reactivation the whole tree is back and the tick reads {tick(window)}, {off_tick} when switched off")
        print("ok")
    finally:
        app.terminate()
        app.wait()


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: check.py <path to the accessibility example>")
    run(sys.argv[1])
