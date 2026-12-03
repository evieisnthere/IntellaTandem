"""Generate the Intella / Tandem logo SVGs.

The wordmark is drawn from geometric strokes rather than a font, so it renders
identically everywhere. The double "ll" in "intella" stands for the Tandem's two
side-by-side drive bays; it is the one blue element against white and silver, and on
its own it is the Tandem mark (app icon).

    python3 make_logo.py [OUT_DIR]
"""

import os
import sys

OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.dirname(os.path.abspath(__file__))

# Wordmark geometry, in logo units. Baseline y=100, x-height top y=44,
# ascender top y=16. Paths run along stroke centres; stroke width W.
W = 11
R = 22.5          # bowl radius at stroke centre (outer diameter 56)
CY = 72           # bowl centre line


def bowl(cx):
    return (f"M{cx + R},{CY} A{R},{R} 0 1 0 {cx - R},{CY} "
            f"A{R},{R} 0 1 0 {cx + R},{CY} Z")


def letters():
    """Return (main_paths, accent_paths, i_dot_rect) for 'intella'."""
    main = []
    # i
    main.append("M5.5,44 V100")
    # n
    main.append("M26.5,44 V100 M26.5,72 A22.5,22.5 0 0 1 71.5,72 V100")
    # t
    main.append("M97,22 V100 M84,49.5 H110")
    # e: crossbar plus a bowl left open at the lower right
    ex, ey = 146 + R * 0.7071, CY + R * 0.7071
    main.append(f"M123.5,72 H168.5 A22.5,22.5 0 1 0 {ex:.2f},{ey:.2f}")
    # a: single-storey, bowl plus right stem
    main.append(bowl(250) + " M272.5,44 V100")
    # ll: the two bays
    accent = ["M187.5,16 V100", "M208.5,16 V100"]
    dot = (0, 24, 11, 11)
    return main, accent, dot


# "TANDEM": thin geometric capitals, centred under the wordmark.
def tandem_paths(x0=60.0, top=114.0, cap=16.0):
    b = top + cap
    s = 14.0       # letter width
    t = 14.0       # tracking
    xs = [x0 + i * (s + t) for i in range(6)]
    T, A, N, D, E, M = xs
    return [
        f"M{T},{top + 1.75} H{T + s} M{T + s / 2},{top} V{b}",
        f"M{A},{b} L{A + s / 2},{top} L{A + s},{b} M{A + 2.9},{b - 5} H{A + s - 2.9}",
        f"M{N},{b} V{top} L{N + s},{b} V{top}",
        f"M{D + 1.75},{top + 1.75} H{D + 6} A{6.25},{6.25} 0 0 1 {D + 6},{b - 1.75} H{D + 1.75} Z",
        f"M{E + s},{top + 1.75} H{E + 1.75} V{b - 1.75} H{E + s} M{E + 1.75},{top + cap / 2} H{E + s - 2}",
        f"M{M + 1.75},{b} V{top + 1} L{M + 9},{top + 10} L{M + 16.25},{top + 1} V{b}",
    ]


def wordmark_group(main_col, accent_col, sub_col, with_tandem=True, extra=""):
    main, accent, (dx, dy, dw, dh) = letters()
    out = [f'<g fill="none" stroke-linecap="butt" stroke-linejoin="miter" {extra}>']
    out.append(f'<g stroke="{main_col}" stroke-width="{W}">'
               + "".join(f'<path d="{p}"/>' for p in main) + "</g>")
    out.append(f'<rect x="{dx}" y="{dy}" width="{dw}" height="{dh}" fill="{main_col}"/>')
    out.append(f'<g stroke="{accent_col}" stroke-width="{W}">'
               + "".join(f'<path d="{p}"/>' for p in accent) + "</g>")
    if with_tandem:
        out.append(f'<g stroke="{sub_col}" stroke-width="3.5" stroke-linejoin="bevel">'
                   + "".join(f'<path d="{p}"/>' for p in tandem_paths()) + "</g>")
    out.append("</g>")
    return "\n".join(out)


def svg(view, body, w=None, h=None, bg=None):
    vx, vy, vw, vh = view
    size = f' width="{w}" height="{h}"' if w else ""
    back = f'<rect x="{vx}" y="{vy}" width="{vw}" height="{vh}" fill="{bg}"/>' if bg else ""
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vx} {vy} {vw} {vh}"{size}>\n'
            f"{back}\n{body}\n</svg>\n")


ACCENT_ON_DARK = "#4f93ee"   # the "ll": the one colour in the logo
ACCENT_ON_LIGHT = "#2a68c8"
GRAPHITE = "#1b1d21"
SILVER = "#c9ccd1"

FILES = {
    # Primary lockups
    "intella_tandem_dark.svg": svg((-10, 6, 298, 136), wordmark_group(GRAPHITE, ACCENT_ON_LIGHT, "#6a6e74")),
    "intella_tandem_light.svg": svg((-10, 6, 298, 136), wordmark_group("#f2f4f6", ACCENT_ON_DARK, SILVER)),
    "intella_dark.svg": svg((-10, 6, 298, 104), wordmark_group(GRAPHITE, GRAPHITE, "", with_tandem=False)),
    "intella_light.svg": svg((-10, 6, 298, 104), wordmark_group("#f2f4f6", "#f2f4f6", "", with_tandem=False)),
    # The Tandem mark: the two bays on their own (app icon)
    "tandem_mark.svg": svg((0, 0, 128, 128),
                           f'<rect width="128" height="128" rx="26" fill="{GRAPHITE}"/>'
                           f'<g stroke="{ACCENT_ON_DARK}" stroke-width="15">'
                           f'<path d="M50.5,26 V102"/><path d="M77.5,26 V102"/></g>'),
}

# Boot screen: 640 x 480 (the console's native output), black, soft white glow.
GLOW = """<defs>
<filter id="glow" x="-30%" y="-60%" width="160%" height="220%">
  <feGaussianBlur in="SourceGraphic" stdDeviation="4" result="b1"/>
  <feGaussianBlur in="SourceGraphic" stdDeviation="14" result="b2"/>
  <feComponentTransfer in="b2" result="b2s"><feFuncA type="linear" slope="0.55"/></feComponentTransfer>
  <feMerge><feMergeNode in="b2s"/><feMergeNode in="b1"/><feMergeNode in="SourceGraphic"/></feMerge>
</filter>
</defs>"""
BOOT_COL = "#eef2f2"
FILES["boot_screen.svg"] = svg(
    (0, 0, 640, 480),
    GLOW + f'<g transform="translate(181,167) scale(1.0)" filter="url(#glow)">'
    + wordmark_group(BOOT_COL, ACCENT_ON_DARK, "#9aa3a5") + "</g>",
    w=640, h=480, bg="#000000",
)

os.makedirs(OUT, exist_ok=True)
for name, data in FILES.items():
    with open(os.path.join(OUT, name), "w") as f:
        f.write(data)
    print("wrote", name)
