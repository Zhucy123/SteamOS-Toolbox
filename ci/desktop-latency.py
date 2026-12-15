"""Measure clicks to the first changed title pixels on the private Xwayland display."""
import ctypes as c
import os
from pathlib import Path
import statistics
import sys
import time

home = Path.home()
if (len(sys.argv) != 3 or Path(sys.argv[2]) != home / "display"
        or os.environ.get("DISPLAY") != ":" + (home / "display").read_text().strip()
        or os.environ.get("XDG_RUNTIME_DIR") != str(home / "run")):
    raise SystemExit("Use desktop-flow-smoke.sh DIST --latency")

x = c.CDLL("libX11.so.6")
xt = c.CDLL("libXtst.so.6")
x.XOpenDisplay.restype = c.c_void_p
display = c.c_void_p(x.XOpenDisplay(None))
window = int(sys.argv[1])


class XImage(c.Structure):
    _fields_ = [(key, c.c_int) for key in ("width", "height", "xoffset", "format")]
    _fields_ += [("data", c.c_void_p), ("order", c.c_int), ("unit", c.c_int),
                 ("bit_order", c.c_int), ("pad", c.c_int), ("depth", c.c_int),
                 ("stride", c.c_int)]


x.XGetImage.restype = c.POINTER(XImage)


def title():
    # Only the title area, excluding the navigation hover/press highlight.
    image = x.XGetImage(display, window, 184, 25, 105, 29, c.c_ulong(-1), 2)
    if not image:
        raise SystemExit("Cannot sample the test window")
    try:
        return c.string_at(image.contents.data, image.contents.stride * image.contents.height)
    finally:
        x.XDestroyImage(image)


def change(page, y, timeout=4, *, xpos=87):
    before = title()
    start = time.monotonic()
    xt.XTestFakeMotionEvent(display, 0, xpos, y, 0)
    xt.XTestFakeButtonEvent(display, 1, 1, 0)
    xt.XTestFakeButtonEvent(display, 1, 0, 0)
    x.XFlush(display)
    while title() == before:
        if time.monotonic() - start > timeout:
            raise SystemExit(f"Navigation did not respond on {page}")
        time.sleep(.002)
    return round((time.monotonic() - start) * 1000, 1)


time.sleep(1.6)
samples = []
for page, y in [("system", 165), ("plugins", 225), ("software", 285),
                ("network", 345), ("update", 405), ("history", 461), ("home", 108)] * 3:
    ms = change(page, y)
    print(page, ms, flush=True)
    samples.append(ms)
    time.sleep(.70)
print("median_ms", statistics.median(samples), "max_ms", max(samples), flush=True)

# Hold the Flatpak inventory open and verify navigation still works. Release it
# after leaving the software page and make sure the old page cannot take over.
(home / "hold-list").touch()
change("software", 285)
change("flatpak catalog", 308, xpos=400)
for _ in range(200):
    if (home / "reading").exists():
        break
    time.sleep(.01)
else:
    raise SystemExit("Flatpak inventory did not start")
print("history_during_inventory_ms", change("history", 461, 2))
current = title()
(home / "hold-list").unlink()
time.sleep(.6)
if not (home / "released").exists() or current != title():
    raise SystemExit("Late inventory interrupted navigation")
print("navigation_during_read passed")
