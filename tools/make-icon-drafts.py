# Generates the draft app icons (SVG + contact sheet) into the folder given as argument:
#   python tools/make-icon-drafts.py assets/icon-drafts
import math, os, sys
OUT = sys.argv[1]


def pts(points):
    return " ".join(f"{x:.1f},{y:.1f}" for x, y in points)


def helix(cx, cy, length, R, turns, band, angle=0, back="#5b6fd6", front=("#ffffff", "#b9c6ff"),
          edge=None, uid="h", sw=0, hl=False, back_op=1.0):
    """A helical ribbon seen from the side, axis along y before rotation.
    Back half first (darker), front half over it (lighter), as a cartoon helix."""
    pitch = length / turns
    n = 28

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
    g = [f'<g transform="translate({cx} {cy}) rotate({angle})">']
    g.append(f'<defs><linearGradient id="{uid}f" x1="0" x2="1" y1="0" y2="0">'
             f'<stop offset="0" stop-color="{front[1]}"/><stop offset=".5" stop-color="{front[0]}"/>'
             f'<stop offset="1" stop-color="{front[1]}"/></linearGradient></defs>')
    t_end = 2 * math.pi * turns
    halves = []
    t = 0.0
    while t < t_end - 1e-6:
        halves.append((t, min(t + math.pi, t_end)))
        t += math.pi
    for i, (a, b) in enumerate(halves):
        if i % 2 == 1:
            g.append(f'<polygon points="{pts(seg(a, b))}" fill="{back}" opacity="{back_op}"{stroke}/>')
    for i, (a, b) in enumerate(halves):
        if i % 2 == 0:
            g.append(f'<polygon points="{pts(seg(a, b))}" fill="url(#{uid}f)"{stroke}/>')
            if hl:
                top = seg(a, b)[: n + 1]
                g.append(f'<polyline points="{pts([(x, y + band * 0.18) for x, y in top])}" fill="none" '
                         f'stroke="#fff" stroke-opacity=".7" stroke-width="{band * 0.12:.1f}" stroke-linecap="round"/>')
    g.append('</g>')
    return "".join(g)


def arrow(x, y, w, h, head, color, angle=0, extra=""):
    """Beta strand arrow pointing up: shaft width w, head width head*w."""
    hw = w * head
    hh = h * 0.38
    p = [(-w / 2, h / 2), (-w / 2, -h / 2 + hh), (-hw / 2, -h / 2 + hh), (0, -h / 2),
         (hw / 2, -h / 2 + hh), (w / 2, -h / 2 + hh), (w / 2, h / 2)]
    return (f'<g transform="translate({x} {y}) rotate({angle})"><polygon points="{pts(p)}" fill="{color}" '
            f'stroke-linejoin="round" {extra}/></g>')


def tile(body, bg="url(#bg)", defs="", r=56, shape=None):
    shape = shape or f'<rect width="256" height="256" rx="{r}" fill="{bg}"/>'
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">'
            f'<defs>{defs}</defs>{shape}{body}</svg>')


def lg(i, a, b, x2=0, y2=1):
    return (f'<linearGradient id="{i}" x1="0" y1="0" x2="{x2}" y2="{y2}">'
            f'<stop offset="0" stop-color="{a}"/><stop offset="1" stop-color="{b}"/></linearGradient>')


def rg(i, a, b):
    return (f'<radialGradient id="{i}" cx=".35" cy=".3" r=".8"><stop offset="0" stop-color="{a}"/>'
            f'<stop offset="1" stop-color="{b}"/></radialGradient>')


def ball(x, y, r, grad):
    return (f'<circle cx="{x}" cy="{y}" r="{r}" fill="url(#{grad})"/>'
            f'<circle cx="{x - r * .32:.1f}" cy="{y - r * .34:.1f}" r="{r * .28:.1f}" fill="#fff" opacity=".55"/>')


def helix_lines(cx, cy, length, R, turns, band, color, angle=0, w=5):
    pitch = length / turns
    out = [f'<g transform="translate({cx} {cy}) rotate({angle})" fill="none" stroke="{color}" '
           f'stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round">']
    for i in range(int(turns * 2)):
        t0 = i * math.pi
        top = []
        for j in range(25):
            t = t0 + math.pi * j / 24
            top.append((R * math.cos(t), -length / 2 + pitch * t / (2 * math.pi) - band / 2))
        bot = [(x, y + band) for x, y in top]
        poly = top + bot[::-1]
        if i % 2 == 0:
            out.append(f'<polygon points="{pts(poly)}" fill="{color}" fill-opacity=".18"/>')
        else:
            out.append(f'<polygon points="{pts(poly)}" stroke-opacity=".45"/>')
    out.append('</g>')
    return "".join(out)


icons = {}

# 01 minimal: one helix on blue
icons["01-helix-minimal"] = tile(
    helix(128, 128, 170, 52, 2.5, 30, angle=24, back="#2d52c4", front=("#ffffff", "#dfe6ff"), uid="a"),
    defs=lg("bg", "#3b6cf0", "#1f3fa8"))

# 02 monogram f: stem and hook with an atom
icons["02-monogram-f"] = tile(
    '<path d="M 98 214 V 98 C 98 62 120 44 158 48" fill="none" stroke="#fff" stroke-width="30" stroke-linecap="round"/>'
    '<path d="M 66 108 H 150" fill="none" stroke="#fff" stroke-width="26" stroke-linecap="round"/>'
    '<circle cx="190" cy="54" r="17" fill="#ffb454"/>'
    '<circle cx="184" cy="48" r="5.5" fill="#fff" opacity=".65"/>',
    defs=lg("bg", "#1d2233", "#2f3a5c"))

# 03 cartoon glyph: helix + beta arrow
icons["03-helix-and-strand"] = tile(
    helix(94, 130, 150, 36, 2.5, 24, back="#4f82e8", front=("#ffffff", "#bcd0ff"), uid="b", edge="#0e1e4d", sw=2)
    + arrow(176, 128, 38, 150, 1.9, "#7be0a4", extra='stroke="#0e3a22" stroke-width="2"'),
    defs=lg("bg", "#1a2038", "#2a3560"))

# 04 complex: target blob with a binder helix docking on it
blob = "M 70 150 C 52 108 84 56 136 58 C 190 60 214 112 194 158 C 176 202 118 214 88 192 C 78 184 74 166 70 150 Z"
icons["04-binder-on-target"] = tile(
    f'<path d="{blob}" fill="#c9d4e6" stroke="#8fa3c7" stroke-width="3"/>'
    '<path d="M 100 150 C 100 118 128 104 150 120" fill="none" stroke="#a9bbdc" stroke-width="4" stroke-linecap="round"/>'
    + helix(178, 92, 118, 22, 2.4, 17, angle=38, back="#b3305f", front=("#ff8fb4", "#f0508a"), uid="c",
            edge="#5a1230", sw=1.6),
    defs=lg("bg", "#ffffff", "#e8edf6"))

# 05 strands: fan of three arrows
cols = ["#7be0a4", "#6aa6ff", "#c9a7f0"]
fan = "".join(arrow(128 + dx, 140, 34, 150, 1.8, c, angle=a,
                    extra='stroke="#0b1020" stroke-opacity=".35" stroke-width="2"')
              for dx, a, c in [(-46, -16, cols[0]), (0, 0, cols[1]), (46, 16, cols[2])])
icons["05-strands-fan"] = tile(fan, defs=lg("bg", "#171b2b", "#262d4a"))

# 06 eye with a helix as pupil
icons["06-eye-helix"] = tile(
    '<path d="M 24 128 C 64 66 192 66 232 128 C 192 190 64 190 24 128 Z" fill="#f3f6ff" stroke="#fff" stroke-width="4"/>'
    '<circle cx="128" cy="128" r="46" fill="url(#iris)"/>'
    + helix(128, 128, 78, 20, 2.0, 15, angle=18, back="#2a3a8a", front=("#ffffff", "#c6d2ff"), uid="d"),
    defs=lg("bg", "#141a2e", "#243056")
    + '<radialGradient id="iris"><stop offset="0" stop-color="#5b8cff"/><stop offset="1" stop-color="#1c3aa8"/></radialGradient>')

# 07 detailed 3D ribbon: shaded helix, strand, glow, shadow
icons["07-ribbon-detailed"] = tile(
    '<ellipse cx="128" cy="228" rx="70" ry="9" fill="#000" opacity=".28"/>'
    '<circle cx="128" cy="116" r="104" fill="url(#glow)"/>'
    + helix(90, 122, 168, 40, 2.7, 27, angle=-8, back="#3a58c8", front=("#ffffff", "#9fb6ff"), uid="e",
            edge="#10215f", sw=2.2, hl=True)
    + arrow(186, 118, 36, 160, 1.9, "url(#ar)", angle=6, extra='stroke="#0f3d28" stroke-width="2.2"')
    + '<polyline points="172,60 174,176" fill="none" stroke="#fff" stroke-opacity=".55" stroke-width="3" stroke-linecap="round"/>',
    defs=lg("bg", "#0f1426", "#222c55")
    + '<radialGradient id="glow"><stop offset="0" stop-color="#4f7bff" stop-opacity=".45"/>'
      '<stop offset="1" stop-color="#4f7bff" stop-opacity="0"/></radialGradient>'
    + lg("ar", "#b7f5cf", "#3fbf7a"))

# 08 molecule: three balls and sticks, dotted arcs for "flex"
icons["08-molecule-balls"] = tile(
    '<g stroke="#9aa6c2" stroke-width="13" stroke-linecap="round" fill="none">'
    '<path d="M 70 176 L 128 98"/><path d="M 128 98 L 190 158"/></g>'
    '<g stroke="#e8ecf6" stroke-width="5" stroke-linecap="round" fill="none" opacity=".7">'
    '<path d="M 70 176 L 128 98"/><path d="M 128 98 L 190 158"/></g>'
    + ball(70, 176, 30, "gb") + ball(128, 98, 36, "gr") + ball(190, 158, 26, "gg")
    + '<path d="M 28 120 C 30 74 66 44 112 40" fill="none" stroke="#3b6cf0" stroke-width="7" stroke-linecap="round" stroke-dasharray="2 14"/>'
    '<path d="M 228 120 C 226 76 196 52 160 46" fill="none" stroke="#3b6cf0" stroke-width="7" stroke-linecap="round" stroke-dasharray="2 14"/>',
    defs=lg("bg", "#ffffff", "#e9eef8") + rg("gb", "#7fb2ff", "#1f4fc4") + rg("gr", "#ff9a9a", "#c42f2f")
    + rg("gg", "#9ae6b4", "#2f9e5e"))

# 09 hexagon, line art
hexp = [(128 + 112 * math.cos(math.radians(60 * i - 90)), 128 + 112 * math.sin(math.radians(60 * i - 90)))
        for i in range(6)]
icons["09-hexagon-lineart"] = tile(
    helix_lines(128, 128, 140, 36, 2.5, 20, "#7fd0ff", angle=-12, w=4.5),
    shape=f'<polygon points="{pts(hexp)}" fill="#12172a" stroke="url(#hg)" stroke-width="7" stroke-linejoin="round"/>',
    defs='<linearGradient id="hg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#5ea2ff"/>'
         '<stop offset="1" stop-color="#7be0a4"/></linearGradient>')

# 10 superposition: two translucent helices (chain colors) on a light tile
icons["10-superposed-pair"] = tile(
    helix(108, 130, 160, 38, 2.4, 24, angle=14, back="#6fcf8d", front=("#c8f5d4", "#86dba2"), uid="g",
          edge="#2f7d4a", sw=2, back_op=.9)
    + '<g opacity=".82">'
    + helix(148, 126, 160, 38, 2.4, 24, angle=-10, back="#a07fd8", front=("#e6d6fb", "#c0a0ee"), uid="i",
            edge="#5d3f99", sw=2, back_op=.9)
    + '</g>',
    defs=lg("bg", "#ffffff", "#e6ebf5"))

os.makedirs(OUT, exist_ok=True)
for k, v in icons.items():
    open(os.path.join(OUT, k + ".svg"), "w", encoding="utf-8").write(v)
print(len(icons), "icons")

cards = []
for k in icons:
    num, name = k.split("-", 1)
    smalls = "".join(f'<img src="{k}.svg" width="{s}" height="{s}">' for s in (64, 32, 16))
    cards.append(f'<div class="c"><img class="big" src="{k}.svg"><div class="sm">{smalls}</div>'
                 f'<div class="l">{num} · {name.replace("-", " ")}</div></div>')
html = ('<html><body style="margin:0;background:#2a2a2a;font-family:Segoe UI,sans-serif;color:#ddd">'
        '<style>.g{display:grid;grid-template-columns:repeat(5,300px);gap:20px;padding:24px}'
        '.c{background:#202020;border-radius:12px;padding:14px}.big{width:272px;height:272px;display:block}'
        '.sm{display:flex;gap:14px;align-items:flex-end;margin-top:10px;height:64px}'
        '.l{margin-top:8px;font-size:14px}</style><div class="g">' + "".join(cards) + '</div></body></html>')
open(os.path.join(OUT, "sheet.html"), "w", encoding="utf-8").write(html)
