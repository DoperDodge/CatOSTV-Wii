#!/usr/bin/env python3
"""The hand of the Wii Remote's pointer: the shapes, and everything made of them.

    python3 assets/wii-hand/draw.py          (needs rsvg-convert and xcursorgen)

writes
    assets/wii-hand/{point,open,closed}.svg        to look at and to edit from
    assets/wii-hand/{point,open,closed}-{1..4}.png what catostv-overlay draws
    target-root/usr/share/icons/CatosTV-Wii/       the same hand as a cursor
                                                   theme, for a screen the
                                                   overlay cannot draw on
    target-root/usr/share/icons/CatosTV-Unseen/    a cursor theme of clear
                                                   pixels, while the overlay
                                                   draws the hands

Where the look comes from is written down in SOURCE.

All hands are drawn on one frame: palm, wrist and number are in the same
place in each of them, only the fingers move. So one can take the place of
another without a jump, and there is one hot spot for all: the tip of the
pointing finger (HOT). A shape is the white inside; the outline is a stroke
around it, wide enough to fill the gaps between the fingers.
"""

import struct
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ICONS = HERE.parents[1] / "target-root/usr/share/icons"
THEME = ICONS / "CatosTV-Wii"
UNSEEN = ICONS / "CatosTV-Unseen"

# The part of the frame that is drawn: x, y, width, height. src/hand.rs and
# the cursors know the hot spot as a share of it.
VIEW = (22, 14, 220, 256)
HOT = (112.5, 32)
OUTLINE = 10.5

# Height of the PNGs: enough for the largest hand on a 4K TV.
PNG_HEIGHT = 320
# Cursor sizes (what XCURSOR_SIZE asks for, times the display's scale) and
# how much taller than that the hand is. It is seen from the sofa.
CURSOR_SIZES = (24, 32, 48, 64, 96)
CURSOR_SCALE = 2.45

# The edge of the hand below the little finger, and the left of the wrist.
SIDE = """L213.1 197 C213.1 206 211 211 206.4 216.8 L199.2 226
C195.8 230.4 194.9 233 194.5 237 C193.6 246 189.4 250.2 182 250.2 L121 250.2
C113.2 250.2 109 246 108.7 238 C108.4 231 106.6 227.6 101.6 223.8"""


def gap(left, right, bottom=137.6, r=1.75):
    """Between two fingers of a folded hand."""
    middle = (left + right) / 2
    return (
        f"L{left} {bottom - r} Q{left} {bottom} {middle} {bottom} "
        f"Q{right} {bottom} {right} {bottom - r}"
    )


def folded(tip):
    """Three fingers folded; the first one ends in a half circle at `tip`."""
    return f"""M98.5 {tip} A14 14 0 0 1 126.5 {tip} {gap(126.5, 130)}
L130 121.8 A14.4 14.4 0 0 1 158.7 121.8 {gap(158.7, 162)}
L162 126.8 A11.9 11.9 0 0 1 185.7 126.8 {gap(185.7, 189)}
L189 135.1 A12.1 12.1 0 0 1 213.1 135.1
{SIDE}
L84.4 210.2 C77.4 204.8 75.5 200 75.5 192 L75.5 162 C75.5 149 81 143 91.9 136
L91.9 160.8 Q91.9 164.4 95.2 164.4 Q98.5 164.4 98.5 160.8 Z"""


HANDS = {
    "point": folded(51.5),
    "closed": folded(117.5),
    "open": f"""M96 160.5 C96.2 146 93.2 120 90 102 L83.6 65 A13.3 13.3 0 0 1 109.8 60.6
L121.2 130.6 Q121.6 132.7 123.5 132.7 L127.6 132.7 Q129.4 132.7 129.4 130.9
L129.4 57.3 A13.2 13.2 0 0 1 155.8 57.3
L155.8 130.9 Q155.8 132.7 157.6 132.7 L161.6 132.7 Q163.4 132.7 163.5 130.9
L167.5 66.8 A12 12 0 0 1 191.5 68.3
L187.6 130.8 Q187.5 132.7 189.4 132.7 L193.6 132.7 Q195.2 132.7 195.5 130.9
L200.6 91.8 A10.8 10.8 0 0 1 222 94.4 L217.3 133 C215.2 152 214.1 176 213.1 197
{SIDE}
L82.6 207.4 C78.8 204.4 76.6 201.6 73.8 197.4 L43.2 156.8 A14.6 14.6 0 0 1 66.6 139.7
L87.6 167.4 C91.2 172 95.9 169.6 96 160.5 Z""",
}

# The player's number on the back of the hand, and the colours that go with
# it: the number, and what the hand fades to at the wrist.
PLAYERS = {
    1: (
        "M139 152 H162.8 V218 H148 V167 H139 Z",
        "#028CFF",
        "#BEE3FE",
    ),
    2: (
        "M133.5 152 H168.5 V191.4 H147.3 V204.6 H168.5 V218 H133.5 V178.6 "
        "H154.7 V165.4 H133.5 Z",
        "#F2353A",
        "#FFCFCF",
    ),
    3: (
        "M133.5 152 H168.5 V218 H133.5 V204.6 H154.7 V191.4 H138.5 V178.6 "
        "H154.7 V165.4 H133.5 Z",
        "#1FAE3C",
        "#C9F0CB",
    ),
    4: (
        "M133.5 152 H147.3 V178.6 H154.7 V152 H168.5 V218 H154.7 V191.4 "
        "H133.5 Z",
        "#F0A100",
        "#FFE9B0",
    ),
}


def svg(hand, player):
    shape = HANDS[hand]
    number, colour, wrist = PLAYERS[player]
    x, y, w, h = VIEW
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x} {y} {w} {h}">
<defs><linearGradient id="skin" x1="0" y1="164" x2="0" y2="239" gradientUnits="userSpaceOnUse">
<stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="{wrist}"/>
</linearGradient></defs>
<path stroke="#000" stroke-width="{2 * OUTLINE:g}" stroke-linejoin="round" d="{shape}"/>
<path fill="url(#skin)" d="{shape}"/>
<path fill="{colour}" d="{number}"/>
</svg>
"""


def render(source, height, target):
    subprocess.run(
        ["rsvg-convert", "-h", str(height), "-o", str(target)],
        input=source.encode(),
        check=True,
    )


def cursor(hand, target):
    """One cursor in all sizes (player 1: apps have one pointer)."""
    x, y, _, h = VIEW
    with tempfile.TemporaryDirectory() as tmp:
        lines = []
        for size in CURSOR_SIZES:
            height = round(size * CURSOR_SCALE)
            render(svg(hand, 1), height, Path(tmp) / f"{size}.png")
            hot = [round((p - o) / h * height) for p, o in zip(HOT, (x, y))]
            lines.append(f"{size} {hot[0]} {hot[1]} {size}.png")
        (Path(tmp) / "sizes").write_text("\n".join(lines) + "\n")
        subprocess.run(["xcursorgen", "-p", tmp, f"{tmp}/sizes", str(target)], check=True)


def unseen(width, target):
    """A cursor nobody sees. The overlay tells from its width what the app
    wanted to show (Shape in crates/catostv-core/src/overlay.rs)."""
    image = struct.pack("<9I", 36, 0xFFFD0002, 32, 1, width, 1, 0, 0, 0)
    table = struct.pack("<3I", 0xFFFD0002, 32, 28)
    head = b"Xcur" + struct.pack("<3I", 16, 0x10000, 1)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(head + table + image + bytes(4 * width))


def main():
    for width, name in enumerate(("default", "pointer", "text"), 1):
        unseen(width, UNSEEN / "cursors" / name)
    for hand in HANDS:
        (HERE / f"{hand}.svg").write_text(svg(hand, 1))
        for player in PLAYERS:
            render(svg(hand, player), PNG_HEIGHT, HERE / f"{hand}-{player}.png")
    cursors = THEME / "cursors"
    cursors.mkdir(parents=True, exist_ok=True)
    # The other names apps ask for are links to these
    # (/usr/local/lib/catostv/wii-cursors).
    for hand, name in (("point", "default"), ("open", "grab"), ("closed", "grabbing")):
        cursor(hand, cursors / name)


if __name__ == "__main__":
    main()
