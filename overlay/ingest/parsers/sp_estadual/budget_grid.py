"""Read fixed-pitch government budget tables from calibrated printed glyphs."""
from collections import Counter
from functools import lru_cache
from itertools import groupby
import io
import json
from pathlib import Path


@lru_cache(maxsize=1)
def calibration():
    data = json.loads(Path(__file__).with_name("budget-glyphs.json").read_text())
    return ({signature: char for signature, char, _, _, _ in data["glyphs"]},
            {signature for signature, _, _, _ in data["edge_bleed"]})


def alphabet():
    return calibration()[0]


def signature(cell):
    box = cell.getbbox()
    if not box:
        return None
    cropped = cell.crop(box)
    pixels = cropped.load()
    rows = []
    for y in range(cropped.height):
        bits = sum((pixels[x, y] != 0) << x for x in range(cropped.width))
        rows.append(format(bits, "x"))
    return str(box[1]) + ":" + ",".join(rows)


def read(raw):
    if not raw.startswith(b"\x89PNG\r\n\x1a\n"):
        return None
    try:
        from PIL import Image, ImageChops, ImageDraw
    except ImportError:
        return None
    with Image.open(io.BytesIO(raw)) as source:
        if source.mode != "RGB" or not 672 <= source.width <= 690 or source.height > 3000:
            return None
        grey = source.convert("L")
        red, green, blue = source.split()
        light_ink = ImageChops.darker(ImageChops.darker(red, green), blue).point(lambda value: 255 if value < 255 else 0)
    ink = grey.point(lambda value: 255 if value < 140 else 0)
    remainder = light_ink.copy()
    mask = ImageDraw.Draw(remainder)
    left = ink.crop((0, 0, 14, ink.height))
    ys = [y for y in range(ink.height) if left.crop((0, y, 14, y + 1)).getbbox()]
    groups = [[y for _, y in g] for _, g in groupby(enumerate(ys), lambda p: p[1] - p[0])]
    if not groups:
        return None
    lefts = Counter(left.crop((0, row[0], 14, row[-1] + 1)).getbbox()[0] for row in groups)
    offset = lefts.most_common(1)[0][0] - 3
    # Native tables use 82 cells with four 8.25 px advances per 33 raster px.
    xs = [round(offset + 1.3 + column * 8.25) for column in range(83)]
    text, unknown = [], []
    for row, ys in enumerate(groups):
        top, end = ys[0] - 4, ys[-1] + 5
        chars = []
        masks = []
        missing = []
        for col in range(82):
            rect = (xs[col], top, xs[col + 1], end)
            strong = signature(ink.crop(rect))
            visible_cell = light_ink.crop(rect)
            all_visible = signature(visible_cell)
            if all_visible:
                all_visible += "@" + str(visible_cell.getbbox()[0])
            masks.append(all_visible or "")
            key = f"{strong or ''}|{all_visible or ''}"
            ch = alphabet().get(key, "�") if all_visible else " "
            if ch == "�":
                missing.append({"row": row, "column": col, "box": rect, "glyph": key})
            chars.append(ch)
        for cell in missing:
            col = cell["column"]
            context = ";".join(masks[col - 1:col + 2]) if 0 < col < 81 else None
            if cell["glyph"].startswith("|") and context in calibration()[1]:
                chars[col] = " "
            else:
                unknown.append(cell)
        if chars[0] != chars[-1] or chars[0] not in ("+", "I"):
            return None
        if chars[0] == "+" and any(ch != "-" for ch in chars[1:-1]):
            return None
        mask.rectangle((xs[0], top, xs[-1] - 1, end - 1), fill=0)
        text.append("".join(chars))
    # Headers, footnotes and graphic elements outside the grid may carry meaning.
    if remainder.getbbox():
        return None
    return {"text": "\n".join(text), "unknown_cells": unknown, "rows": len(text), "columns": 82}
