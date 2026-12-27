"""Draws the logo and the moving picture at the top of the README.

Use: python tools/readme-images.py

Each comes in two files, for light and dark pages. The letters come from the app's own
font: as outlines in the logo, and as a small embedded font in the room, so both look the
same everywhere. This needs fontTools (`pip install fonttools`). The results are
committed, so nobody has to run it to build Roomwright.
"""

import base64
import io
import math
import re
from pathlib import Path

from fontTools import subset
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent
FONTS = ROOT / "crates/rw-ui/ui/fonts"
ICONS = ROOT / "crates/rw-ui/ui/icons"
OUT = ROOT / "docs/images"

# The app's own colours, from crates/rw-ui/ui/theme.slint.
LIGHT = {
    "panel": "#ffffff", "sunken": "#e4e9ed", "frame": "#c6cfd6", "edge": "#84929d",
    "ink": "#1a2329", "soft": "#51606b", "blue": "#1a5bb8", "green": "#17734a",
    "orange": "#9a4f06", "on-marker": "#ffffff",
}
DARK = {
    "panel": "#1e262c", "sunken": "#10151a", "frame": "#394650", "edge": "#7a8b97",
    "ink": "#e8edf0", "soft": "#a6b4be", "blue": "#8bb8f7", "green": "#74cf9f",
    "orange": "#f2ad63", "on-marker": "#0f171d",
}

number = lambda value: f"{value:.2f}".rstrip("0").rstrip(".")


def icon(name):
    """The shapes of an icon, without the tag around them."""
    text = (ICONS / f"{name}.svg").read_text(encoding="utf-8")
    return re.search(r"<svg[^>]*>(.*)</svg>", text, re.S)[1]


def outline(text, font, size, x, baseline):
    """A line of text as one path, and how wide it is."""
    face = TTFont(FONTS / font)
    glyphs, names, widths = face.getGlyphSet(), face.getBestCmap(), face["hmtx"]
    scale = size / face["head"].unitsPerEm
    pen = SVGPathPen(glyphs, ntos=number)
    at = x
    for letter in text:
        name = names[ord(letter)]
        glyphs[name].draw(TransformPen(pen, (scale, 0, 0, -scale, at, baseline)))
        at += widths[name][0] * scale
    return pen.getCommands(), at - x


def embedded(text):
    """Just the letters that are used, as a font inside the picture."""
    rules = []
    for weight, name in ((400, "Regular"), (600, "SemiBold"), (700, "Bold")):
        face = TTFont(FONTS / f"AtkinsonHyperlegibleNext-{name}.ttf")
        options = subset.Options(layout_features=["kern"], hinting=False, notdef_outline=True)
        cut = subset.Subsetter(options)
        cut.populate(text=text)
        cut.subset(face)
        face.flavor = "woff"
        file = io.BytesIO()
        face.save(file)
        data = base64.b64encode(file.getvalue()).decode()
        rules.append(
            f"@font-face{{font-family:Next;font-weight:{weight};"
            f"src:url(data:font/woff;base64,{data}) format('woff')}}"
        )
    return "".join(rules)


def save(name, svg):
    OUT.mkdir(parents=True, exist_ok=True)
    path = OUT / name
    path.write_text(svg + "\n", encoding="utf-8", newline="\n")
    print(f"{path.relative_to(ROOT)}: {len(svg) / 1024:.0f} KB")


# ---- The logo: a room with an open door and the teacher's desk


def logo(colours):
    words, width = outline("Roomwright", "AtkinsonHyperlegibleNext-Bold.ttf", 47, 80, 48.5)
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {math.ceil(80 + width)} 64" role="img" aria-label="Roomwright">
<style>
.line{{fill:none;stroke:#fff;stroke-width:3.4;stroke-linecap:round;stroke-linejoin:round;stroke-dasharray:1;animation:draw 1.1s .15s cubic-bezier(.5,0,.2,1) backwards}}
.door{{animation-duration:.7s;animation-delay:.95s}}
.desk{{fill:#fff;transform-box:fill-box;transform-origin:center;animation:pop .45s 1.45s cubic-bezier(.3,1.6,.5,1) backwards}}
.words{{fill:{colours["ink"]};animation:arrive .7s .55s cubic-bezier(.2,.8,.2,1) backwards}}
@keyframes draw{{from{{stroke-dashoffset:1}}to{{stroke-dashoffset:0}}}}
@keyframes pop{{from{{transform:scale(0)}}}}
@keyframes arrive{{from{{opacity:0;transform:translateX(-14px)}}}}
@media (prefers-reduced-motion:reduce){{*{{animation:none!important}}}}
</style>
<rect width="64" height="64" rx="14" fill="#1a5bb8"/>
<g transform="translate(12 12) scale(2)" stroke-width="1.7">
<path class="line" style="stroke-width:1.7" pathLength="1" d="M12 17h5V3H3v14h4"/>
<path class="line door" style="stroke-width:1.7" pathLength="1" d="M7 17a5 5 0 0 1 5-5v5"/>
<rect class="desk" x="9.8" y="5.8" width="4.4" height="3.2" rx=".6"/>
</g>
<path class="words" d="{words}"/>
</svg>"""


# ---- The room: what a teacher sees and does, over and over

STUDENTS = [
    ("Amira", "essay", "B"), ("Ben", "web", "B"), ("Chloé", "drawing", "B"),
    ("Dev", "sheet", "A"), ("Ella", "essay", "B"), ("Grace", "graph", "C"),
    ("Hugo", "code", "B"), ("Imani", "sheet", "B"), ("Jonas", "graph", "B"),
    ("Kira", "drawing", "A"), ("Olivia", "web", "B"), ("Priya", "essay", "B"),
]
COLUMNS = 6
HAND = "Priya"
ANSWERS = ["Evaporation", "Condensation", "Rain"]
LOOP = 26  # seconds

# When each part is on, in percent of the loop.
PARTS = [
    ("live", "look", "Live pictures", "green", 0, 23, "Every screen, where the student really sits."),
    ("eyes", "eyes-up", "Eyes up", "ink", 23, 43, "Every screen asks for attention, in your words."),
    ("lock", "protected", "Lock keyboards", "orange", 43, 61, "Hands off until you let go. A crash lets go too."),
    ("ask", "ask", "Ask a question", "blue", 61, 98, "“Vapour cools and forms clouds. What is that?”"),
]


def rows(widths, left, top, gap):
    return "".join(
        f'<rect x="{left}" y="{top + index * gap}" width="{width}" height="4" rx="1"/>'
        for index, width in enumerate(widths)
    )


def screens():
    """What students have open, drawn like the ones on the website."""
    grid = "".join(f"M6 {18 + row * 12}h86" for row in range(7))
    grid += "".join(f"M{number(6 + column * 28.6)} 18v72" for column in range(4))
    bars = "".join(
        f'<rect x="{100 + index * 11}" y="{90 - height}" width="8" height="{height}" '
        f'style="animation-delay:{number(index * -0.9)}s"/>'
        for index, height in enumerate([38, 56, 24, 66, 46])
    )
    return {
        "essay": '<path fill="#fff" d="M34 14h92v86H34z"/><path fill="#33424d" d="M44 22h46v6H44z"/>'
        f'<g fill="#b4c0c9">{rows([72, 68, 72, 50], 44, 36, 9)}<rect class="typing" x="44" y="72" width="60" height="4" rx="1"/></g>',
        "web": f'<g fill="#b4c0c9"><rect x="8" y="14" width="144" height="7" rx="3"/>{rows([66, 58, 66, 40], 84, 29, 9)}{rows([144, 120], 8, 80, 8)}</g>'
        '<path fill="#cfe3f5" d="M8 27h66v44H8z"/><path fill="#8fbf9f" d="M8 71 26 48l14 14 12-10 22 19z"/>',
        "sheet": f'<path fill="none" stroke="#c0cbd3" d="{grid}"/><g class="bars" fill="#5b8fd6">{bars}</g>',
        "code": f'<path fill="#1f2a32" d="M0 10h160v90H0z"/><g fill="#8bb8f7">{rows([34, 22], 10, 20, 32)}</g>'
        f'<g fill="#a6b4be">{rows([58, 44], 20, 28, 8)}{rows([70], 20, 60, 8)}<rect class="typing" x="30" y="68" width="52" height="4" rx="1"/></g>'
        f'<g fill="#74cf9f">{rows([28], 82, 28, 8)}</g>',
        "drawing": '<path fill="#fff" d="M22 16h130v78H22z"/><circle fill="#f2c879" cx="120" cy="36" r="10"/>'
        '<path fill="#8fbf9f" d="M22 94V74l34-26 28 22 20-14 48 30v8z"/>'
        f'<path class="line drawing" d="M34 84c20-14 38 8 58-4s30-4 48 0"/><g fill="#b4c0c9">{rows([8, 8, 8, 8], 6, 20, 12)}</g>',
        "graph": '<path class="line" style="stroke:#7c8d99;stroke-width:1.6" d="M20 18v68h126"/>'
        f'<path class="line drawing" d="M20 76c22 0 26-46 48-46s24 34 44 34 18-30 34-34"/><g fill="#b4c0c9">{rows([30], 104, 20, 8)}</g>',
    }


def frames(name, start, end, off, on, quick=1.6):
    """A state that comes and goes once in every loop."""
    return (
        f"@keyframes {name}{{0%,{number(start)}%{{{off}}}{number(start + quick)}%,{number(end)}%{{{on}}}"
        f"{number(min(100, end + quick))}%,100%{{{off}}}}}"
    )


def room(colours):
    width, height = 960, 412
    board_height, frame, padding = 294, 9, 24
    aisle, gap = 34, 12
    inner = width - 2 * (frame + padding)
    desk = (inner - 3 * gap - 2 * aisle) / COLUMNS
    glass = desk * 0.625
    row_height = glass + 38

    def place(index):
        column, row = index % COLUMNS, index // COLUMNS
        x = frame + padding + column * desk + math.ceil(column / 2) * gap + (column // 2) * aisle
        return x, frame + padding + 4 + row * row_height

    def wave(index):
        """How long a wave from the teacher's desk takes to get here."""
        column, row = index % COLUMNS, index // COLUMNS
        return math.hypot(column - (COLUMNS - 1) / 2, 1.4 - row) * 0.13

    pictures = screens()
    defs = "".join(
        f'<g id="{name}"><path fill="#eef1f4" d="M0 0h160v100H0z"/>{shapes}<path fill="#c9d3db" d="M0 0h160v10H0z"/>'
        f'<path fill="#8494a0" d="M5.200 5a1.800 1.800 0 1 0 3.600 0a1.800 1.800 0 1 0-3.600 0M12.200 5a1.800 1.800 0 1 0 3.600 0a1.800 1.800 0 1 0-3.600 0"/></g>'
        for name, shapes in pictures.items()
    )
    scale = desk / 160
    parts = [
        f'<rect width="{width}" height="{board_height}" rx="9" fill="{colours["frame"]}"/>',
        f'<rect x="{frame}" y="{frame}" width="{width - 2 * frame}" height="{board_height - 2 * frame}" fill="{colours["panel"]}" stroke="{colours["edge"]}"/>',
    ]
    for index, (name, work, answer) in enumerate(STUDENTS):
        x, y = place(index)
        late = f"animation-delay:{number(wave(index))}s"
        # Students need a moment to think.
        thought = f"animation-delay:{number(0.6 + (index * 7 % 12) * 0.28)}s"
        wash, marker = ("#e2ecf9", "#1a5bb8") if answer == "B" else ("#fcebd8", "#9a4f06")
        centre = f"translate({number(80 - 17)} {number(50 - 17)}) scale(1.7)"
        parts.append(
            f'<g transform="translate({number(x)} {number(y)})"><g transform="scale({number(scale * 1000)}e-3)" clip-path="url(#glass)">'
            f'<use href="#{work}"/>'
            f'<g class="cover eyes" style="{late}"><path fill="#16232c" d="M0 0h160v100H0z"/><g class="icon" stroke="#8bb8f7" transform="{centre}">{icon("eyes-up")}</g></g>'
            f'<g class="cover lock" style="{late}"><path fill="#3c2004" fill-opacity=".6" d="M0 0h160v100H0z"/><g class="icon" stroke="#ffd9ae" transform="{centre}">{icon("protected")}</g></g>'
            f'<g class="cover ask" style="{thought}"><path fill="{wash}" d="M0 0h160v100H0z"/><text class="letter" x="80" y="67" style="fill:{marker}">{answer}</text></g>'
            f'</g><rect class="edge" style="{late}" width="{number(desk)}" height="{number(glass)}" rx="4"/>'
        )
        if name == HAND:
            parts.append(
                f'<g class="hand"><rect x="5" y="5" width="28" height="22" rx="11" fill="#9a4f06"/><g class="icon" stroke="#fff" transform="translate(11.500 8.500) scale(.75)">{icon("hand")}</g></g>'
            )
        parts.append(f'<text class="name" y="{number(glass + 18)}">{name}</text></g>')

    # The tray under the board, with a marker for everything the teacher can do.
    top = board_height - 4
    parts.append(
        f'<path fill="{colours["sunken"]}" stroke="{colours["edge"]}" d="M4 {top}h{width - 8}v{height - top - 10}a9 9 0 0 1-9 9H13a9 9 0 0 1-9-9z"/>'
        f'<path fill="{colours["frame"]}" d="M4 {top}h{width - 8}v5H4z"/>'
    )
    at = 22
    marker_width = (width - 2 * at - 3 * 10) / 4
    for index, (part, picture, title, cap, *_, says) in enumerate(PARTS):
        x = at + index * (marker_width + 10)
        parts.append(
            f'<g transform="translate({number(x)} {top + 17})"><g class="marker {part}-on">'
            f'<rect width="{number(marker_width)}" height="38" rx="5" fill="{colours["panel"]}" stroke="{colours["edge"]}"/>'
            f'<path fill="{colours[cap]}" d="M5 0h6v38H5a5 5 0 0 1-5-5V5a5 5 0 0 1 5-5z"/>'
            f'<rect class="lit {part}-lit" width="{number(marker_width)}" height="38" rx="5" stroke="{colours["ink"]}"/>'
            f'<g class="icon" stroke="{colours["ink"]}" transform="translate(23 10) scale(.9)">{icon(picture)}</g>'
            f'<text class="button" x="49" y="24.500">{title}</text></g></g>'
        )
        parts.append(f'<text class="says {part}-says" x="{at}" y="{top + 90}">{says}</text>')
    counts = [sum(answer == letter for *_, answer in STUDENTS) for letter in "ABC"]
    left = at + 2 * (marker_width + 10) + 40
    each = (width - at - left) / 3
    for index, (label, count) in enumerate(zip(ANSWERS, counts)):
        x = left + index * each
        full = each - 38
        parts.append(
            f'<g class="ask-says says" transform="translate({number(x)} {top + 68})"><text class="tally" y="10">{"ABC"[index]} {label}</text>'
            f'<rect y="17" width="{number(full)}" height="9" rx="3" fill="{colours["frame"]}"/>'
            f'<rect class="grow" y="17" width="{number(full * count / len(STUDENTS))}" height="9" rx="3" fill="{colours["blue"]}"/>'
            f'<text class="tally count" x="{number(full + 8)}" y="25.500">{count}</text></g>'
        )

    letters = "".join(name for name, *_ in STUDENTS) + "".join(ANSWERS) + "ABC0123456789"
    letters += "".join(part[2] + part[6] for part in PARTS)
    css = [
        embedded("".join(sorted(set(letters + " ")))),
        "text{font-family:Next,'Segoe UI',sans-serif;fill:" + colours["ink"] + "}",
        ".name{font-size:13.500px;font-weight:600}.button{font-size:15px;font-weight:600}"
        ".says{font-size:16px}.tally{font-size:13px}.count{font-weight:700}"
        ".letter{font-size:50px;font-weight:700;text-anchor:middle}",
        ".icon{fill:none;stroke-width:1.600;stroke-linecap:round;stroke-linejoin:round}",
        ".line{fill:none;stroke:#b9582a;stroke-width:2.400;stroke-linecap:round}",
        f".edge{{fill:none;stroke:{colours['edge']};stroke-width:2}}",
        ".cover,.hand,.says,.lit{opacity:0}.lit{fill:none;stroke-width:2}",
        # This is what people who prefer no movement see.
        ".live-lit,.live-says,.hand{opacity:1}.live-on{transform:translateY(-5px)}",
        ".cover,.hand,.typing,.grow,.bars rect{transform-box:fill-box;transform-origin:center}",
        ".typing,.grow{transform-origin:left}.bars rect{transform-origin:bottom}",
        "@media (prefers-reduced-motion:no-preference){",
        ".typing{animation:type 4s steps(18) infinite}.drawing{stroke-dasharray:170;animation:draw 7s ease-in-out infinite}"
        ".bars rect{animation:sway 4.500s ease-in-out infinite alternate}",
        f".cover,.hand,.says,.lit,.marker,.edge,.grow{{animation:{LOOP}s cubic-bezier(.2,.8,.2,1) infinite}}",
        ".eyes{animation-name:eyes}.lock{animation-name:lock}.ask{animation-name:ask}.edge{animation-name:edge}.hand{animation-name:hand}.grow{animation-name:grow}",
        "".join(f".{part}-on{{animation-name:{part}-on}}.{part}-lit,.{part}-says{{animation-name:{part}-lit}}" for part, *_ in PARTS),
        "}",
        "@keyframes type{0%{transform:scaleX(.04)}75%,100%{transform:none}}",
        "@keyframes draw{0%{stroke-dashoffset:170}55%,92%{stroke-dashoffset:0;opacity:1}100%{stroke-dashoffset:0;opacity:0}}",
        "@keyframes sway{from{transform:scaleY(.72)}}",
    ]
    when = {part: (start, end) for part, _, _, _, start, end, _ in PARTS}
    up, down = "opacity:0;transform:translateY(100%)", "opacity:1;transform:none"
    css.append(frames("eyes", when["eyes"][0], when["eyes"][1] - 1.6, up, down))
    css.append(frames("lock", when["lock"][0], when["lock"][1] - 1.6, "opacity:0", "opacity:1"))
    css.append(frames("ask", when["ask"][0] + 2, when["ask"][1] - 14, "opacity:0;transform:scale(.8)", "opacity:1;transform:none"))
    css.append(frames("edge", when["lock"][0], when["lock"][1] - 1.6, f"stroke:{colours['edge']}", f"stroke:{colours['orange']}"))
    css.append(frames("hand", 8, 20, "opacity:0;transform:scale(.4)", "opacity:1;transform:none", 1))
    css.append(
        f"@keyframes grow{{0%,{when['ask'][0] + 3}%{{transform:scaleX(0)}}{when['ask'][0] + 18}%,100%{{transform:none}}}}"
    )
    still, lifted = "transform:none", "transform:translateY(-5px)"
    for part, (start, end) in when.items():
        if start == 0:
            css.append(f"@keyframes {part}-on{{0%,{end}%{{{lifted}}}{end + 1.2}%,98.400%{{{still}}}100%{{{lifted}}}}}")
            css.append(f"@keyframes {part}-lit{{0%,{end - 1}%{{opacity:1}}{end}%,98.400%{{opacity:0}}100%{{opacity:1}}}}")
        else:
            css.append(frames(f"{part}-on", start, end, still, lifted, 1.2))
            css.append(frames(f"{part}-lit", start, end - 1, "opacity:0", "opacity:1", 1))
    label = (
        "A drawing of a classroom with twelve student screens. A student raises a hand. Then every "
        "screen asks for attention, the keyboards are locked, and the class answers a question."
    )
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" role="img" aria-label="{label}">\n'
        f"<style>{''.join(css)}</style>\n"
        f'<defs><clipPath id="glass"><rect width="160" height="100" rx="4"/></clipPath>{defs}</defs>\n' + "\n".join(parts) + "\n</svg>"
    )


if __name__ == "__main__":
    save("logo.svg", logo(LIGHT))
    save("logo-dark.svg", logo(DARK))
    save("room.svg", room(LIGHT))
    save("room-dark.svg", room(DARK))
