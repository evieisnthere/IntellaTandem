"""Writes a hierarchical KiCad 9 schematic from a design (see design.py).

Every pin gets a short wire stub ending in a net label (signals) or a power
symbol (supplies), so the sheets stay readable without a hand-drawn wire
mesh; unused pins get a no-connect flag. Global labels join sheets."""

import math
import os
import uuid as _uuid

import kicadlib as kl
import sexp
from sexp import Sym

GRID = 1.27
STUB = 2.54
PAGE = {"A4": (297, 210), "A3": (420, 297), "A2": (594, 420), "A1": (841, 594)}
_ns = _uuid.UUID("6f1c3e1e-2d2b-4a6c-9b5e-7a3d1e0c4b21")


def uid(*key):
    return str(_uuid.uuid5(_ns, "/".join(map(str, key))))


def snap(v):
    return round(round(v / GRID) * GRID, 4)


def S(x):
    return Sym(x)


def font(size=1.27, justify=None, hide=False):
    e = [S("effects"), [S("font"), [S("size"), size, size]]]
    if justify:
        e.append([S("justify")] + [S(j) for j in justify.split()])
    if hide:
        e.append([S("hide"), S("yes")])
    return e


def prop(key, value, x, y, rot=0, hide=False, justify=None):
    return [S("property"), key, value, [S("at"), x, y, rot], font(justify=justify, hide=hide)]


def text_len(s, size=1.27):
    return len(s) * size * 0.75 + 2.0


class Sheet:
    def __init__(self, name, file, paper="A3"):
        self.name, self.file, self.paper = name, file, paper
        self.items = []
        self.lib = {}
        self.uuid = uid("sheet", file)


def _power_symbol(net):
    """Power nets are drawn with power-port symbols whose value is the net."""
    return "power:GND" if net in ("GND",) else "power:VCC"


def build(design, out_dir, project):
    root_uuid = uid("root", project)
    sheets = {}
    for sd in design.sheets:
        sheets[sd[0]] = Sheet(sd[0], sd[1], sd[2] if len(sd) > 2 else "A3")
    power_nets = set(design.power_nets)
    pwr_count = [0]
    flagged = set()

    def add_lib(sheet, lib_id):
        if lib_id not in sheet.lib:
            sheet.lib[lib_id] = kl.symbol(lib_id)
        return sheet.lib[lib_id]

    def power_port(sheet, net, x, y, out):
        lib_id = _power_symbol(net)
        sym = add_lib(sheet, lib_id)
        pwr_count[0] += 1
        ref = f"#PWR{pwr_count[0]:04d}"
        # GND points down by default, VCC up; turn them to face away from the pin
        dx, dy = out
        if lib_id == "power:GND":
            rot = {(0, 1): 0, (0, -1): 180, (1, 0): 90, (-1, 0): 270}[(dx, dy)]
        else:
            rot = {(0, -1): 0, (0, 1): 180, (1, 0): 270, (-1, 0): 90}[(dx, dy)]
        u = uid("pwr", sheet.file, ref)
        lx, ly = kl.place(x, y, rot, 0, 3.2 if lib_id != "power:GND" else -3.2)
        sheet.items.append([S("symbol"), [S("lib_id"), lib_id], [S("at"), x, y, rot], [S("unit"), 1],
                            [S("exclude_from_sim"), S("no")], [S("in_bom"), S("yes")], [S("on_board"), S("yes")],
                            [S("dnp"), S("no")], [S("uuid"), u],
                            prop("Reference", ref, x, y, 0, hide=True),
                            prop("Value", net, lx, ly, 0),
                            prop("Footprint", "", x, y, 0, hide=True),
                            prop("Datasheet", "", x, y, 0, hide=True),
                            [S("pin"), "1", [S("uuid"), uid(u, "p")]],
                            [S("instances"), [S("project"), project,
                                              [S("path"), f"/{root_uuid}/{sheet.uuid}", [S("reference"), ref], [S("unit"), 1]]]]])

    def flag(sheet, net, x, y, out):
        lib_id = "power:PWR_FLAG"
        add_lib(sheet, lib_id)
        pwr_count[0] += 1
        ref = f"#FLG{pwr_count[0]:04d}"
        u = uid("flg", sheet.file, ref)
        sheet.items.append([S("symbol"), [S("lib_id"), lib_id], [S("at"), x, y, 0], [S("unit"), 1],
                            [S("exclude_from_sim"), S("no")], [S("in_bom"), S("yes")], [S("on_board"), S("yes")],
                            [S("dnp"), S("no")], [S("uuid"), u],
                            prop("Reference", ref, x, y, 0, hide=True),
                            prop("Value", "PWR_FLAG", x, y - 3.81, 0, hide=True),
                            prop("Footprint", "", x, y, 0, hide=True),
                            prop("Datasheet", "", x, y, 0, hide=True),
                            [S("pin"), "1", [S("uuid"), uid(u, "p")]],
                            [S("instances"), [S("project"), project,
                                              [S("path"), f"/{root_uuid}/{sheet.uuid}", [S("reference"), ref], [S("unit"), 1]]]]])

    def label(sheet, net, x, y, out):
        rot = {(1, 0): 0, (-1, 0): 180, (0, -1): 90, (0, 1): 270}[out]
        just = "left" if rot in (0, 90) else "right"
        kind = "global_label" if net in design.global_nets else "label"
        u = uid("lbl", sheet.file, net, x, y)
        e = [S(kind), net]
        if kind == "global_label":
            e += [[S("shape"), S("bidirectional")]]
        e += [[S("at"), x, y, rot], font(justify=just), [S("uuid"), u]]
        if kind == "global_label":
            e.append(prop("Intersheetrefs", "${INTERSHEET_REFS}", x, y, 0, hide=True))
        sheet.items.append(e)

    def wire(sheet, a, b):
        sheet.items.append([S("wire"), [S("pts"), [S("xy"), a[0], a[1]], [S("xy"), b[0], b[1]]],
                            [S("stroke"), [S("width"), 0], [S("type"), S("default")]], [S("uuid"), uid("w", sheet.file, a, b)]])

    def noconn(sheet, x, y):
        sheet.items.append([S("no_connect"), [S("at"), x, y], [S("uuid"), uid("nc", sheet.file, x, y)]])

    # ---- place parts sheet by sheet, flowing left to right in rows
    cursor = {}
    first_end = {}
    driven = set()
    for part in design.parts:
        for p in part._pins:
            n = part.net_of(p)
            if n and p.etype == "power_out":
                driven.add(n)
    for part in design.parts:
        sheet = sheets[part.sheet]
        sym = add_lib(sheet, part.lib_id)
        pins = kl.pins(sym)
        for unit in kl.units(sym):
            upins = [p for p in pins if p.unit in (0, unit)]
            x0, y0, x1, y1 = kl.bbox(sym, unit)
            # room for labels on whichever sides have pins
            names = [len(part.net_of(p) or "") for p in upins]
            # label room on each side that has pins (labels run outwards)
            side = {}
            for p in upins:
                o = kl.outward(p.angle, 0)
                side[o] = max(side.get(o, 0), len(part.net_of(p) or "") * 1.0 + 6)
            left, right = side.get((-1, 0), 3), side.get((1, 0), 3)
            up, down = side.get((0, -1), 3), side.get((0, 1), 3)
            lab = left
            w = (x1 - x0) + left + right + 6
            h = (y1 - y0) + up + down + 4
            pw, ph = PAGE[sheet.paper]
            cx, cy, rowh = cursor.get(sheet.name, (25.0, 30.0, 0.0))
            if cx + w > pw - 20:
                cx, cy, rowh = 25.0, cy + rowh + 6, 0.0
            px, py = snap(cx + lab - x0), snap(cy + up + y1)
            cursor[sheet.name] = (cx + w + 4, cy, max(rowh, h))
            u = uid("sym", part.ref, unit)
            props = [prop("Reference", part.ref, px + x1 + 1.27, py - y1 - 1.27, justify="left"),
                     prop("Value", part.value, px + x1 + 1.27, py - y1 + 1.27, justify="left"),
                     prop("Footprint", part.footprint, px, py, hide=True),
                     prop("Datasheet", part.datasheet or kl.prop(sym, "Datasheet") or "~", px, py, hide=True),
                     prop("Description", kl.prop(sym, "Description"), px, py, hide=True)]
            for k, v in part.fields.items():
                props.append(prop(k, v, px, py, hide=True))
            ent = [S("symbol"), [S("lib_id"), part.lib_id], [S("at"), px, py, 0], [S("unit"), unit],
                   [S("exclude_from_sim"), S("no")], [S("in_bom"), S("yes" if part.in_bom else "no")],
                   [S("on_board"), S("yes")], [S("dnp"), S("yes" if part.dnp else "no")],
                   [S("uuid"), u]] + props
            for p in upins:
                ent.append([S("pin"), p.number, [S("uuid"), uid(u, "pin", p.number)]])
            ent.append([S("instances"), [S("project"), project,
                                         [S("path"), f"/{root_uuid}/{sheet.uuid}", [S("reference"), part.ref], [S("unit"), unit]]]])
            sheet.items.append(ent)
            part.uuids[unit] = (sheet.uuid, u)
            seen = set()
            for p in upins:
                x, y = kl.place(px, py, 0, p.x, p.y)
                if (x, y) in seen:      # stacked pins share one connection
                    continue
                seen.add((x, y))
                net = part.net_of(p)
                if net is None:
                    noconn(sheet, x, y)
                    continue
                out = kl.outward(p.angle, 0)
                ex, ey = x + out[0] * STUB, y + out[1] * STUB
                wire(sheet, (x, y), (ex, ey))
                first_end.setdefault(net, (sheet, ex, ey, out))
                if net in power_nets:
                    power_port(sheet, net, ex, ey, out)
                else:
                    label(sheet, net, ex, ey, out)

    # a PWR_FLAG on each supply whose real source (a connector, a switch,
    # a filter) isn't a power-output pin ERC could see
    for net in sorted(design.needs_flag - driven):
        if net in first_end:
            sheet, x, y, out = first_end[net]
            flag(sheet, net, x, y, out)

    # ---- write sub-sheets
    for sheet in sheets.values():
        pw, ph = PAGE[sheet.paper]
        doc = [S("kicad_sch"), [S("version"), 20250114], [S("generator"), "eeschema"], [S("generator_version"), "9.0"],
               [S("uuid"), sheet.uuid], [S("paper"), sheet.paper],
               [S("title_block"), [S("title"), f"Intella Tandem mainboard: {sheet.name}"],
                [S("date"), design.date], [S("rev"), design.rev], [S("company"), "Intella (Tandem project)"],
                [S("comment"), 1, "Generated by hardware/mainboard/gen; edit design.py, not this file"]],
               [S("lib_symbols")] + list(sheet.lib.values())]
        doc += sheet.items
        doc += [[S("sheet_instances"), [S("path"), "/", [S("page"), "1"]]], [S("embedded_fonts"), S("no")]]
        open(os.path.join(out_dir, sheet.file), "w").write(sexp.dump(doc) + "\n")

    # ---- root sheet: one block per sub-sheet plus notes
    items = []
    for i, sheet in enumerate(sheets.values()):
        x, y = 30 + (i % 3) * 120, 50 + (i // 3) * 60
        items.append([S("sheet"), [S("at"), x, y], [S("size"), 90, 35], [S("exclude_from_sim"), S("no")],
                      [S("in_bom"), S("yes")], [S("on_board"), S("yes")], [S("dnp"), S("no")],
                      [S("fields_autoplaced"), S("yes")],
                      [S("stroke"), [S("width"), 0.1524], [S("type"), S("solid")]],
                      [S("fill"), [S("color"), 0, 0, 0, 0.0]], [S("uuid"), sheet.uuid],
                      prop("Sheetname", sheet.name, x, y - 0.7, justify="left bottom"),
                      prop("Sheetfile", sheet.file, x, y + 35.6, justify="left top"),
                      [S("instances"), [S("project"), project, [S("path"), f"/{root_uuid}", [S("page"), str(i + 2)]]]]])
    for k, line in enumerate(design.notes):
        items.append([S("text"), line, [S("exclude_from_sim"), S("no")], [S("at"), 30, 190 + k * 5, 0],
                      font(justify="left bottom"), [S("uuid"), uid("note", k)]])
    root = [S("kicad_sch"), [S("version"), 20250114], [S("generator"), "eeschema"], [S("generator_version"), "9.0"],
            [S("uuid"), root_uuid], [S("paper"), "A3"],
            [S("title_block"), [S("title"), "Intella Tandem mainboard"], [S("date"), design.date],
             [S("rev"), design.rev], [S("company"), "Intella (Tandem project)"],
             [S("comment"), 1, "Raspberry Pi Compute Module 5 carrier: the Tandem as real hardware"],
             [S("comment"), 2, "CM5 symbol/footprints from Raspberry Pi's CM5 IO Board design files"]],
            [S("lib_symbols")]] + items + [
        [S("sheet_instances"), [S("path"), "/", [S("page"), "1"]]] +
        [], [S("embedded_fonts"), S("no")]]
    open(os.path.join(out_dir, project + ".kicad_sch"), "w").write(sexp.dump(root) + "\n")
    return root_uuid
