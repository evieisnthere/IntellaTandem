"""Loads KiCad symbols (stock libraries plus the project's own) and works out
where each pin's connection point lands once the symbol is placed."""

import copy
import math
import os
from dataclasses import dataclass

import sexp
from sexp import Sym

STOCK = "/usr/share/kicad/symbols"
HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT_LIBS = {"Tandem": os.path.join(HERE, "..", "lib", "Tandem.kicad_sym")}

_cache = {}


def _lib(name):
    if name not in _cache:
        path = PROJECT_LIBS.get(name) or os.path.join(STOCK, name + ".kicad_sym")
        tree = sexp.parse(open(path).read())
        _cache[name] = {x[1]: x for x in sexp.find_all(tree, "symbol")}
    return _cache[name]


@dataclass
class Pin:
    number: str
    name: str
    etype: str
    x: float          # connection point, symbol space (y up)
    y: float
    angle: int        # direction from the connection point into the body
    unit: int
    hidden: bool


def _rename_units(sym, old, new):
    for sub in sexp.find_all(sym, "symbol"):
        if sub[1].startswith(old + "_"):
            sub[1] = new + sub[1][len(old):]


def symbol(lib_id):
    """The symbol, flattened (derived symbols merged into their parent) and
    renamed to its full lib_id, as a schematic's lib_symbols wants it."""
    lib, name = lib_id.split(":", 1)
    syms = _lib(lib)
    s = copy.deepcopy(syms[name])
    ext = sexp.find(s, "extends")
    if ext:
        parent = symbol(f"{lib}:{ext[1]}")
        merged = copy.deepcopy(parent)
        merged[1] = name
        _rename_units(merged, parent[1].split(":", 1)[1], name)
        # the child's properties replace the parent's
        props = {p[1]: p for p in sexp.find_all(s, "property")}
        for i, x in enumerate(merged):
            if isinstance(x, list) and x and x[0] == "property" and x[1] in props:
                merged[i] = props.pop(x[1])
        idx = max(i for i, x in enumerate(merged) if isinstance(x, list) and x and x[0] == "property")
        for p in props.values():
            idx += 1
            merged.insert(idx, p)
        s = merged
    s[1] = lib_id
    _rename_units(s, name, lib_id.split(":", 1)[1])
    # sub-symbols keep the bare name: "Device:R" -> units "R_0_1"
    return s


def prop(sym, key):
    p = [x for x in sexp.find_all(sym, "property") if x[1] == key]
    return p[0][2] if p else ""


def pins(sym):
    out = []
    for sub in sexp.find_all(sym, "symbol"):
        parts = sub[1].rsplit("_", 2)
        unit = int(parts[-2])
        for p in sexp.find_all(sub, "pin"):
            at = sexp.find(p, "at")
            name = sexp.find(p, "name")[1]
            num = sexp.find(p, "number")[1]
            hidden = "hide" in p or bool(sexp.find(p, "hide"))
            out.append(Pin(num, name, str(p[1]), float(at[1]), float(at[2]), int(float(at[3])) if len(at) > 3 else 0, unit, hidden))
    return out


def units(sym):
    us = {p.unit for p in pins(sym)}
    us.discard(0)
    return sorted(us) or [1]


def bbox(sym, unit):
    """Symbol-space bounding box (x0, y0, x1, y1) of a unit's pins and body."""
    xs, ys = [], []
    for sub in sexp.find_all(sym, "symbol"):
        u = int(sub[1].rsplit("_", 2)[-2])
        if u not in (0, unit):
            continue
        for g in sub:
            if not isinstance(g, list):
                continue
            if g[0] == "rectangle":
                for k in ("start", "end"):
                    e = sexp.find(g, k)
                    xs.append(float(e[1])); ys.append(float(e[2]))
            elif g[0] in ("polyline",):
                for xy in sexp.find_all(sexp.find(g, "pts"), "xy"):
                    xs.append(float(xy[1])); ys.append(float(xy[2]))
            elif g[0] == "circle":
                c = sexp.find(g, "center"); r = float(sexp.find(g, "radius")[1])
                xs += [float(c[1]) - r, float(c[1]) + r]; ys += [float(c[2]) - r, float(c[2]) + r]
            elif g[0] == "pin":
                at = sexp.find(g, "at")
                ln = float(sexp.find(g, "length")[1])
                a = math.radians(float(at[3]) if len(at) > 3 else 0)
                x, y = float(at[1]), float(at[2])
                xs += [x, x + ln * math.cos(a)]; ys += [y, y + ln * math.sin(a)]
    if not xs:
        return (-2.54, -2.54, 2.54, 2.54)
    return (min(xs), min(ys), max(xs), max(ys))


def place(px, py, rot, x, y):
    """Symbol-space point -> schematic point for a symbol at (px, py) rotated
    `rot` degrees counter-clockwise (schematic y grows downwards)."""
    a = math.radians(rot)
    rx = x * math.cos(a) - y * math.sin(a)
    ry = x * math.sin(a) + y * math.cos(a)
    return (round(px + rx, 4), round(py - ry, 4))


def outward(angle, rot):
    """Unit vector (schematic space) pointing away from the body at a pin."""
    a = math.radians(angle + rot + 180)
    return (round(math.cos(a)), round(-math.sin(a)))
