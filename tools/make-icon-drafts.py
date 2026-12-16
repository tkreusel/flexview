# Draws the draft app icons (SVG + a contact sheet) into the folder given as argument:
#   python tools/make-icon-drafts.py assets/icon-drafts
#
# Rules the drafts follow (so they do not read as generated clip art):
#  - flat fills from the app's own palette (chain colors, UI blue, UI gray); no
#    gradients, glows, gloss highlights or floating shadows
#  - one idea per icon, everything inside a 32 unit safe margin of the 256 grid
#  - one tile shape (rounded square, radius 56) or no tile at all
#  - overlaps are separated with a knockout gap in the tile color, not a shadow
#  - nothing thinner than 6 units, so it survives 16 px
import math
import os
import sys

OUT = sys.argv[1]

# The app's palette (crates/core/src/color.rs, crates/app/src/theme.rs).
PURPLE, PURPLE_D = "#c2a4cf", "#9a7fae"      # chain A
GREEN, GREEN_D = "#a6dba0", "#7fb97a"        # chain B
BLUE_LIGHT = "#92c5de"                       # chain C
SALMON, SALMON_D = "#f4a582", "#cf7f5c"      # chain D
UI_BLUE, UI_BLUE_LIGHT = "#0078d4", "#9ccbf3"
INK = "#1f1f1f"                              # UI background
PAPER = "#f2f1ec"
LINE = "#1a1a1a"                             # silhouette color of the 3D view


def pts(points):
    return " ".join(f"{x:.1f},{y:.1f}" for x, y in points)


def helix(cx, cy, length, R, turns, band, angle=0, front=PURPLE, back=PURPLE_D, edge=None, sw=6, fill=True):
    """Helical ribbon from the side, axis along y before rotation: back halves
    first, front halves over them. `fill=False` draws only the outline."""
    pitch = length / turns
    n = 24

    def seg(t0, t1):
        top, bot = [], []
        for i in range(n + 1):
            t = t0 + (t1 - t0) * i / n
            x = R * math.cos(t)
            y = -length / 2 + pitch * t / (2 * math.pi)
            top.append((x, y - band / 2))
            bot.append((x, y + band / 2))
        return top + bot[::-1]

    stroke = f' stroke="{edge}" stroke-width="{sw}" stroke-linejoin="round"' if edge else ""
    halves, t = [], 0.0
    t_end = 2 * math.pi * turns
    while t < t_end - 1e-6:
        halves.append((t, min(t + math.pi, t_end)))
        t += math.pi
    out = [f'<g transform="translate({cx} {cy}) rotate({angle})">']
    for want_front in (False, True):
        for i, (a, b) in enumerate(halves):
            if (i % 2 == 0) == want_front:
                colour = (front if want_front else back) if fill else "none"
                out.append(f'<polygon points="{pts(seg(a, b))}" fill="{colour}"{stroke}/>')
    out.append("</g>")
    return "".join(out)


def arrow(x, y, w, h, head, colour, angle=0, edge=None, sw=6):
    """Beta strand arrow pointing up (angle 180: down)."""
    hw, hh = w * head, h * 0.36
    p = [(-w / 2, h / 2), (-w / 2, -h / 2 + hh), (-hw / 2, -h / 2 + hh), (0, -h / 2),
         (hw / 2, -h / 2 + hh), (w / 2, -h / 2 + hh), (w / 2, h / 2)]
    stroke = f' stroke="{edge}" stroke-width="{sw}" stroke-linejoin="round"' if edge else ""
    return f'<g transform="translate({x} {y}) rotate({angle})"><polygon points="{pts(p)}" fill="{colour}"{stroke}/></g>'


def tile(body, colour):
    shape = f'<rect width="256" height="256" rx="56" fill="{colour}"/>' if colour else ""
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">{shape}{body}</svg>'


icons = {}

# 01 the app's own look: flat pastel ribbons with the dark silhouette line of the 3D view
icons["01-ribbons-light"] = tile(
    helix(90, 128, 156, 38, 2, 34, edge=LINE)
    + arrow(182, 128, 40, 156, 1.9, GREEN, edge=LINE),
    PAPER)

# 02 the same without outlines on the UI's dark gray
icons["02-ribbons-dark"] = tile(
    helix(90, 128, 156, 38, 2, 34) + arrow(182, 128, 40, 156, 1.9, GREEN),
    INK)

# 03 one helix, white on the UI blue: the minimal mark
icons["03-helix-blue"] = tile(helix(128, 128, 172, 48, 2, 40, front="#ffffff", back=UI_BLUE_LIGHT), UI_BLUE)

# 04 monogram f: a stem, a hook and a crossbar in the UI blue
icons["04-monogram-f"] = tile(
    f'<path d="M 120 218 V 104 C 120 72 142 56 180 56" fill="none" stroke="{PAPER}" stroke-width="34" stroke-linecap="round"/>'
    f'<path d="M 76 122 H 166" fill="none" stroke="#3794ff" stroke-width="30" stroke-linecap="round"/>',
    INK)

# 05 binder on target: a helix docked on a round target, separated by a gap in the tile color
icons["05-binder-on-target"] = tile(
    f'<circle cx="98" cy="136" r="66" fill="{BLUE_LIGHT}"/>'
    + helix(182, 128, 156, 28, 2, 32, angle=10, front=SALMON, back=SALMON_D, edge=INK, sw=8),
    INK)

# 06 superposition: a filled helix and the same helix as an outline, slightly off
icons["06-superposed"] = tile(
    helix(112, 132, 160, 40, 2, 36)
    + helix(138, 122, 160, 40, 2, 36, edge=LINE, sw=7, fill=False),
    PAPER)

# 07 beta sheet: antiparallel strands, evenly spaced
icons["07-sheet"] = tile(
    arrow(66, 128, 34, 164, 1.5, GREEN) + arrow(128, 128, 34, 164, 1.5, GREEN, angle=180)
    + arrow(190, 128, 34, 164, 1.5, GREEN),
    INK)

# 08 view frame: the corners of a viewport around a helix
def corner(x, y, dx, dy, arm=44):
    return (f'<path d="M {x + dx * arm} {y} H {x} V {y + dy * arm}" fill="none" stroke="{PAPER}" '
            f'stroke-width="14" stroke-linejoin="miter"/>')

icons["08-view-frame"] = tile(
    corner(48, 48, 1, 1) + corner(208, 48, -1, 1) + corner(48, 208, 1, -1) + corner(208, 208, -1, -1)
    + helix(128, 128, 104, 28, 2, 24),
    INK)

# 09 hinge: a domain swinging about a pivot, its old position as an outline
icons["09-hinge"] = tile(
    f'<rect x="120" y="112" width="100" height="32" rx="16" fill="none" stroke="{UI_BLUE_LIGHT}" stroke-width="7"/>'
    f'<rect x="36" y="112" width="100" height="32" rx="16" fill="#ffffff"/>'
    f'<g transform="rotate(-40 128 128)"><rect x="112" y="112" width="108" height="32" rx="16" fill="#ffffff"/></g>'
    f'<circle cx="128" cy="128" r="12" fill="{UI_BLUE}"/><circle cx="128" cy="128" r="5" fill="{SALMON}"/>',
    UI_BLUE)

# 10 glyph only, no tile: reads on light and dark task bars
icons["10-helix-glyph"] = tile(helix(128, 128, 208, 58, 2, 50), None)

os.makedirs(OUT, exist_ok=True)
for old in os.listdir(OUT):
    if old.endswith(".svg"):
        os.remove(os.path.join(OUT, old))
for k, v in icons.items():
    open(os.path.join(OUT, k + ".svg"), "w", encoding="utf-8").write(v)

cards = []
for k in icons:
    num, name = k.split("-", 1)

    def row(bg, extra=""):
        imgs = "".join(f'<img src="{k}.svg" width="{s}" height="{s}">' for s in (64, 32, 16))
        return f'<div class="sm" style="background:{bg};{extra}">{imgs}</div>'

    cards.append(
        f'<div class="c"><img class="big" src="{k}.svg">'
        f'{row("#1f1f1f")}{row("#f3f3f3")}{row("#1f1f1f", "filter:grayscale(1)")}'
        f'<div class="l">{num} · {name.replace("-", " ")}</div></div>')
html = ('<html><body style="margin:0;background:#2a2a2a;font-family:Segoe UI,sans-serif;color:#ddd">'
        '<style>.g{display:grid;grid-template-columns:repeat(5,300px);gap:20px;padding:24px}'
        '.c{background:#2e2e2e;border-radius:12px;padding:14px}.big{width:272px;height:272px;display:block;'
        'background:repeating-conic-gradient(#3a3a3a 0 25%,#333 0 50%) 0 0/20px 20px;border-radius:0}'
        '.sm{display:flex;gap:14px;align-items:flex-end;margin-top:8px;padding:6px 8px;border-radius:6px}'
        '.l{margin-top:8px;font-size:14px}</style><div class="g">' + "".join(cards) + '</div></body></html>')
open(os.path.join(OUT, "sheet.html"), "w", encoding="utf-8").write(html)
print(len(icons), "icons")
