"""Makes the screenshots for the website and the README.

Use: python tools/site-pictures.py <folder with pictures> [<another folder>…]

The pictures come from Roomwright itself, with its made-up class:

    tools/shots.sh target/shots
    cargo run -p roomwright-student --example student-shots -- target/student-shots 1.5

site/src/shots/list.json says which ones are used, what they are called and what they
show. This writes them as WebP files, each with a small version that shows its most
important part, and writes the list of screenshots in the README. Without folders it
only writes the README. Needs Pillow (`pip install pillow`).
"""

import json
import sys
from concurrent.futures import ThreadPoolExecutor
from html import escape
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
SHOTS = ROOT / "site/src/shots"
README = ROOT / "README.md"
SITE = "https://roomwright.arunsanjeev.dev"

SMALL = (800, 500)
PER_ROW = 3
AROUND = 36  # pixels beside a dialog in its small picture
BEGIN, END = "<!-- screenshots -->", "<!-- /screenshots -->"


def desktop() -> Image.Image:
    """What a student's window stands on in its small picture."""
    width, height = SMALL
    sky = Image.linear_gradient("L").resize(SMALL)
    picture = Image.composite(
        Image.new("RGB", SMALL, "#7fa9b5"), Image.new("RGB", SMALL, "#1c4657"), sky
    )
    draw = ImageDraw.Draw(picture)
    draw.ellipse((-0.3 * width, 0.66 * height, 0.75 * width, 2 * height), fill="#35656f")
    draw.ellipse((0.3 * width, 0.76 * height, 1.4 * width, 2.2 * height), fill="#264f5a")
    return picture


def focus(picture: Image.Image, entry: dict) -> list[int] | None:
    """The left, the top and the width of what matters."""
    where = entry.get("focus")
    if where != "window":
        return where
    # Everything around a dialog is darker, so only the dialog has pure white in it.
    lightest = ImageChops.darker(*(ImageChops.darker(a, b) for a, b in pairs(picture)))
    box = lightest.point(lambda level: 255 * (level == 255)).getbbox()
    if box is None:
        sys.exit(f"there is no dialog in {entry['file']}")
    ratio = SMALL[0] / SMALL[1]
    width = max(box[2] - box[0], (box[3] - box[1]) * ratio) + 2 * AROUND
    width = min(width, picture.width, picture.height * ratio)
    left = (box[0] + box[2] - width) / 2
    top = (box[1] + box[3] - width / ratio) / 2
    left = min(max(left, 0), picture.width - width)
    top = min(max(top, 0), picture.height - width / ratio)
    return [int(left), int(top), int(width)]


def pairs(picture: Image.Image) -> list[tuple[Image.Image, Image.Image]]:
    red, green, blue = picture.convert("RGB").split()
    return [(red, green), (green, blue)]


def small(picture: Image.Image, entry: dict, part: list[int] | None) -> Image.Image:
    if place := entry.get("on"):
        room = (SMALL[0] * (0.62 if place == "top" else 0.84), SMALL[1] * 0.88)
        scale = min(room[0] / picture.width, room[1] / picture.height, 1)
        window = picture.resize(
            (round(picture.width * scale), round(picture.height * scale)), Image.LANCZOS
        )
        left = (SMALL[0] - window.width) // 2
        top = 0 if place == "top" else (SMALL[1] - window.height) // 2
        if place == "right":
            left, top = SMALL[0] - window.width - 24, SMALL[1] - window.height - 24
        whole = desktop()
        whole.paste(window, (left, top), window.convert("RGBA").getchannel("A"))
        return whole
    left, top, width = part or (0, 0, picture.width)
    height = min(width * SMALL[1] / SMALL[0], picture.height - top)
    cut = picture.convert("RGB").crop((left, top, left + width, round(top + height)))
    scale = max(SMALL[0] / cut.width, SMALL[1] / cut.height)
    cut = cut.resize((round(cut.width * scale), round(cut.height * scale)), Image.LANCZOS)
    return cut.crop((0, 0, *SMALL))


def convert_one(entry: dict, folders: list[Path]) -> tuple[dict, list[str]]:
    """Writes one screenshot. Returns what is worth knowing about it, and its files."""
    name = entry["file"]
    source = entry.get("from", name)
    versions = {name: source}
    if entry.get("dark"):
        # Student windows come as "-light" and "-dark".
        versions[f"{name}-dark"] = f"{source.removesuffix('-light')}-dark"
    fact, part = {}, None
    for target, source in versions.items():
        found = [path for folder in folders if (path := folder / f"{source}.png").exists()]
        if not found:
            sys.exit(f"{source}.png isn't in any of the folders")
        picture = Image.open(found[0])
        if not fact:
            part = focus(picture, entry)
            fact = {"size": picture.size} | ({"focus": part} if part else {})
        picture.save(SHOTS / f"{target}.webp", quality=80, method=6)
        small(picture, entry, part).save(SHOTS / f"small/{target}.webp", quality=76, method=6)
    return fact, [f"{target}.webp" for target in versions]


def convert(chapters: dict, folders: list[Path]) -> None:
    entries = [entry for entries in chapters.values() for entry in entries]
    (SHOTS / "small").mkdir(parents=True, exist_ok=True)
    with ThreadPoolExecutor() as workers:
        done = list(workers.map(lambda entry: convert_one(entry, folders), entries))
    facts = {entry["file"]: fact for entry, (fact, _) in zip(entries, done)}
    wanted = {file for _, files in done for file in files}
    for path in [*SHOTS.glob("*.webp"), *(SHOTS / "small").glob("*.webp")]:
        if path.name not in wanted:
            path.unlink()
    lines = (f"  {json.dumps(name)}: {json.dumps(fact)}" for name, fact in sorted(facts.items()))
    text = "{\n" + ",\n".join(lines) + "\n}\n"
    (SHOTS / "facts.json").write_text(text, encoding="utf-8", newline="\n")
    print(f"{len(facts)} screenshots, {len(wanted) - len(facts)} of them in dark colours too")


def write_readme(chapters: dict) -> None:
    lines = []
    for chapter, entries in chapters.items():
        many = "1 picture" if len(entries) == 1 else f"{len(entries)} pictures"
        lines += ["<details open>", f"<summary><b>{escape(chapter)}</b> ({many})</summary>", "<br>", ""]
        lines.append("<table>")
        for at in range(0, len(entries), PER_ROW):
            lines.append("<tr>")
            for entry in entries[at : at + PER_ROW]:
                file, title = entry["file"], escape(entry["title"])
                lines.append(
                    f'<td width="33%" valign="top"><a href="site/src/shots/{file}.webp">'
                    f'<img src="site/src/shots/small/{file}.webp" alt="{escape(entry["alt"])}"></a>'
                    f"<br><b>{title}</b></td>"
                )
            lines.append("</tr>")
        lines += ["</table>", "</details>", ""]
    count = sum(len(entries) for entries in chapters.values())
    intro = (
        f"All {count} of them show the program itself with its practice class, where every student "
        f"is made up.\nClick one to see it in full size, or [turn the pages on the website]({SITE})."
    )
    text = README.read_text(encoding="utf-8")
    before, rest = text.split(BEGIN)
    _, after = rest.split(END)
    text = f"{before}{BEGIN}\n{intro}\n\n" + "\n".join(lines) + f"{END}{after}"
    README.write_text(text, encoding="utf-8", newline="\n")


def main() -> None:
    chapters = json.loads((SHOTS / "list.json").read_text(encoding="utf-8"))
    if folders := [Path(folder) for folder in sys.argv[1:]]:
        convert(chapters, folders)
    write_readme(chapters)


main()
