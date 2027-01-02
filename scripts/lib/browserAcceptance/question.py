"""Answers a question that a Chromium browser itself asks, as a screen reader would.

    python3 question.py <part of the question's title> <button> <seconds to wait>

Such a question ("... has requested additional permissions") belongs to the
browser and not to a page, so no DevTools command reaches it. Its buttons are in
the accessibility tree of the desktop, also of a browser without a window.

Prints {"text": [...], "pressed": true}, or "pressed": false if the question is
still there, and no text if there was none.
"""
import json
import sys
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi  # noqa: E402

# A web page can look like a question of the browser, and is never one.
PAGES = ("document web", "document frame")


def walk(node, depth=0):
    """Every part below `node`, except what is inside a page."""
    try:
        role, count = node.get_role_name(), node.get_child_count()
    except Exception:  # It is gone by now.
        return
    yield node, role
    if depth > 30 or role in PAGES:
        return
    for index in range(count):
        try:
            child = node.get_child_at_index(index)
        except Exception:
            continue
        if child is not None:
            yield from walk(child, depth + 1)


def name_of(node):
    try:
        return node.get_name() or ""
    except Exception:
        return ""


def find(title, button):
    for node, role in walk(Atspi.get_desktop(0)):
        if role not in ("alert", "dialog") or title not in name_of(node):
            continue
        parts = list(walk(node))
        buttons = [part for part, kind in parts if "button" in kind and name_of(part) == button]
        if buttons:
            words = [name_of(part) for part, kind in parts if kind in ("static", "label")]
            return buttons[0], [name_of(node), *filter(None, words)]
    return None


def main():
    title, button, seconds = sys.argv[1], sys.argv[2], float(sys.argv[3])
    Atspi.init()
    until = time.monotonic() + seconds
    text = None
    while time.monotonic() < until:
        found = find(title, button)
        if found:
            text = list(dict.fromkeys(found[1]))
            # A browser ignores what comes right after its question appeared, so
            # that nobody says yes by accident. It is answered once it is gone.
            time.sleep(0.6)
            found[0].do_action(0)
            time.sleep(0.3)
        elif text:
            break
        else:
            time.sleep(0.2)
    print(json.dumps({"text": text, "pressed": bool(text) and find(title, button) is None}))


main()
