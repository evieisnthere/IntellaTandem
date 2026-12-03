"""Build the Intella Tandem console and controller 3D models.

Run with Blender's Python module (pip install bpy):

    python build_models.py OUT_DIR [--quick] [--no-render]

Writes tandem.blend, tandem_console.glb, tandem_controller.glb and PNG renders
into OUT_DIR. --quick renders small, low-sample previews.

All dimensions below are in millimetres unless named otherwise; the scene is in
metres (glTF convention), converted with mm().
"""

import math
import os
import sys

import bpy  # must be imported before bmesh
import bmesh
import numpy as np
from mathutils import Vector

ARGS = [a for a in sys.argv[1:] if not a.startswith("--")]
OUT = os.path.abspath(ARGS[0] if ARGS else ".")
QUICK = "--quick" in sys.argv
NO_RENDER = "--no-render" in sys.argv


def mm(*v):
    return tuple(x * 0.001 for x in v) if len(v) > 1 else v[0] * 0.001


# --------------------------------------------------------------------------
# Scene and material helpers
# --------------------------------------------------------------------------

bpy.ops.wm.read_factory_settings(use_empty=True)
SCENE = bpy.context.scene


def material(name, color, metallic=0.0, rough=0.5, emission=None, estr=0.0,
             transmission=0.0, coat=0.0, image=None, aniso=0.0):
    m = bpy.data.materials.new(name)
    try:
        m.use_nodes = True
    except AttributeError:
        pass
    nt = m.node_tree
    b = nt.nodes.get("Principled BSDF")
    b.inputs["Base Color"].default_value = (*color, 1.0)
    b.inputs["Metallic"].default_value = metallic
    b.inputs["Roughness"].default_value = rough
    if transmission:
        b.inputs["Transmission Weight"].default_value = transmission
    if coat:
        b.inputs["Coat Weight"].default_value = coat
        b.inputs["Coat Roughness"].default_value = 0.05
    if aniso:
        b.inputs["Anisotropic"].default_value = aniso
    if emission:
        b.inputs["Emission Color"].default_value = (*emission, 1.0)
        b.inputs["Emission Strength"].default_value = estr
    if image is not None:
        tex = nt.nodes.new("ShaderNodeTexImage")
        tex.image = image
        tex.interpolation = "Closest"
        nt.links.new(tex.outputs["Color"], b.inputs["Base Color"])
        if estr:
            nt.links.new(tex.outputs["Color"], b.inputs["Emission Color"])
    m.diffuse_color = (*color, 1.0)
    return m


M = {
    "graphite": material("Graphite plastic", (0.035, 0.037, 0.042), rough=0.42),
    "graphite_gloss": material("Graphite gloss", (0.03, 0.032, 0.036), rough=0.18, coat=0.6),
    "alu": material("Brushed aluminium", (0.80, 0.80, 0.82), metallic=1.0, rough=0.28, aniso=0.6),
    "alu_dark": material("Dark aluminium", (0.35, 0.36, 0.38), metallic=1.0, rough=0.35),
    "black_gloss": material("Black gloss", (0.008, 0.008, 0.01), rough=0.08, coat=1.0),
    "black": material("Black plastic", (0.012, 0.012, 0.014), rough=0.55),
    "satin": material("Satin bay cover", (0.07, 0.072, 0.08), rough=0.35),
    "rubber": material("Rubber", (0.02, 0.02, 0.022), rough=0.85),
    "print_dark": material("Print dark", (0.05, 0.05, 0.055), rough=0.5),
    "print_light": material("Print light", (0.70, 0.72, 0.75), rough=0.5),
    "contact": material("Port contact", (0.6, 0.55, 0.35), metallic=1.0, rough=0.3),
    "vfd": material("VFD glow", (0.1, 0.9, 0.85), emission=(0.25, 1.0, 0.9), estr=7.0),
    "led_green": material("LED green", (0.1, 1.0, 0.3), emission=(0.2, 1.0, 0.35), estr=12.0),
    "btn_teal": material("Button teal", (0.05, 0.45, 0.48), rough=0.15, coat=1.0),
    "btn_amber": material("Button amber", (0.85, 0.48, 0.05), rough=0.15, coat=1.0),
    "btn_coral": material("Button coral", (0.80, 0.16, 0.14), rough=0.15, coat=1.0),
    "btn_violet": material("Button violet", (0.35, 0.18, 0.62), rough=0.15, coat=1.0),
    "backdrop": material("Backdrop", (0.16, 0.165, 0.175), rough=0.7),
}


def collection(name):
    c = bpy.data.collections.new(name)
    SCENE.collection.children.link(c)
    return c


def link(name, me, mat, coll, loc=(0, 0, 0), rot=(0, 0, 0)):
    if mat is not None:
        me.materials.append(mat)
    o = bpy.data.objects.new(name, me)
    coll.objects.link(o)
    o.location = loc
    o.rotation_euler = rot
    return o


def add_bevel(o, width, segments=3):
    if width:
        b = o.modifiers.new("Bevel", "BEVEL")
        b.width = width
        b.segments = segments
        b.limit_method = "ANGLE"
    return o


def box(name, size, loc, mat, coll, bevel=0.0, rot=(0, 0, 0)):
    me = bpy.data.meshes.new(name)
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1.0)
    bmesh.ops.scale(bm, vec=size, verts=bm.verts)
    bm.to_mesh(me)
    bm.free()
    return add_bevel(link(name, me, mat, coll, loc, rot), bevel)


def cylinder(name, r, depth, loc, mat, coll, bevel=0.0, rot=(0, 0, 0), segs=64):
    me = bpy.data.meshes.new(name)
    bm = bmesh.new()
    bmesh.ops.create_cone(bm, cap_ends=True, segments=segs, radius1=r,
                          radius2=r, depth=depth)
    bm.to_mesh(me)
    bm.free()
    return add_bevel(link(name, me, mat, coll, loc, rot), bevel)


def text(name, body, size, loc, mat, coll, rot=(0, 0, 0), align="CENTER",
         extrude=0.00015):
    cu = bpy.data.curves.new(name, "FONT")
    cu.body = body
    cu.size = size
    cu.align_x = align
    cu.align_y = "CENTER"
    cu.extrude = extrude
    tmp = bpy.data.objects.new(name + "_curve", cu)
    coll.objects.link(tmp)
    bpy.context.view_layer.update()
    dg = bpy.context.evaluated_depsgraph_get()
    me = bpy.data.meshes.new_from_object(tmp.evaluated_get(dg))
    bpy.data.objects.remove(tmp)
    bpy.data.curves.remove(cu)
    return link(name, me, mat, coll, loc, rot)


def cut(target, cutter):
    b = target.modifiers.new("Cut " + cutter.name, "BOOLEAN")
    b.operation = "DIFFERENCE"
    b.object = cutter
    b.solver = "EXACT"
    cutter.hide_render = True
    cutter.hide_viewport = True
    return cutter


def finalize(objs, angle=math.radians(35)):
    """Apply modifiers, drop boolean cutters, and smooth-shade by angle."""
    bpy.context.view_layer.update()
    dg = bpy.context.evaluated_depsgraph_get()
    cutters = set()
    for o in objs:
        for mod in o.modifiers:
            if mod.type == "BOOLEAN" and mod.object:
                cutters.add(mod.object)
    for o in objs:
        if o in cutters or o.type != "MESH":
            continue
        if o.modifiers:
            me = bpy.data.meshes.new_from_object(o.evaluated_get(dg))
            o.modifiers.clear()
            old = o.data
            o.data = me
            if old.users == 0:
                bpy.data.meshes.remove(old)
        bm = bmesh.new()
        bm.from_mesh(o.data)
        for f in bm.faces:
            f.smooth = True
        for e in bm.edges:
            if len(e.link_faces) != 2 or e.calc_face_angle(0) > angle:
                e.smooth = False
        bm.to_mesh(o.data)
        bm.free()
    for c in cutters:
        bpy.data.objects.remove(c)


# --------------------------------------------------------------------------
# Console
# --------------------------------------------------------------------------
#
# Wide, low hi-fi style deck. 380 x 282 x 79 mm overall including feet.
# Front, top row: Bay A (DVD/CD tray) and Bay B (module bay, blanking plate
# fitted at launch). Front, bottom row: four controller ports, a VFD status
# display, the Intella Key save slot and the power button.

FRONT = -136.0  # y of the fascia's front face, mm


def build_console():
    c = collection("Console")
    parts = []
    P = parts.append

    # Body and fascia
    body = box("Body", mm(376, 270, 72), mm(0, 5, 42), M["graphite"], c, bevel=mm(4))
    fascia = box("Fascia", mm(384, 12, 74), mm(0, -130, 42), M["alu"], c, bevel=mm(1.5))
    P(body)
    P(fascia)

    def front_cut(name, x, z, w, h):
        P(cut(fascia, box(name, mm(w, 30, h), mm(x, -130, z), None, c)))

    # Row 1: the two bays
    for x in (-88, 88):
        front_cut(f"Bay cut {x}", x, 58, 148, 24)
    P(box("Bay A tray", mm(144, 4, 20), mm(-88, -132.5, 58), M["black_gloss"], c, bevel=mm(0.6)))
    P(box("Bay A tray lip", mm(130, 1, 1.2), mm(-88, -134.6, 52), M["graphite"], c))
    P(text("Bay A label", "A", mm(9), mm(-154, -134.6, 58),
           M["print_light"], c, rot=(math.pi / 2, 0, 0)))
    P(text("Bay A media", "DVD  ·  CD", mm(4), mm(-40, -134.6, 58),
           M["print_light"], c, rot=(math.pi / 2, 0, 0)))

    P(box("Bay B cover", mm(144, 4, 20), mm(88, -132.5, 58), M["satin"], c, bevel=mm(0.6)))
    P(box("Bay B grip", mm(40, 2, 4), mm(88, -134.4, 58), M["black"], c, bevel=mm(0.4)))
    P(text("Bay B label", "B", mm(9), mm(22, -134.6, 58),
           M["print_light"], c, rot=(math.pi / 2, 0, 0)))
    P(text("Bay B caption", "MODULE BAY", mm(3.2), mm(140, -134.6, 58),
           M["print_light"], c, rot=(math.pi / 2, 0, 0)))

    # Strip between rows: wordmarks and eject buttons
    P(text("Wordmark", "intella", mm(7.5), mm(-162, FRONT - 0.1, 41),
           M["print_dark"], c, rot=(math.pi / 2, 0, 0), align="LEFT"))
    P(text("Model name", "TANDEM", mm(5), mm(16, FRONT - 0.1, 41),
           M["print_dark"], c, rot=(math.pi / 2, 0, 0), align="LEFT"))
    for name, x in (("Eject A", -24), ("Eject B", 152)):
        P(box(name, mm(14, 3, 4.5), mm(x, FRONT - 0.5, 41), M["graphite_gloss"], c, bevel=mm(1.2)))

    # Row 2: controller ports
    for i, x in enumerate((-150, -126, -102, -78)):
        front_cut(f"Port cut {i + 1}", x, 24, 17, 9)
        P(box(f"Port {i + 1}", mm(16, 4, 8), mm(x, -130.5, 24), M["black"], c))
        P(box(f"Port {i + 1} tongue", mm(10, 1.2, 2.2), mm(x, -133.0, 24), M["contact"], c))
        P(text(f"Port {i + 1} label", str(i + 1), mm(4), mm(x, FRONT - 0.1, 15),
               M["print_dark"], c, rot=(math.pi / 2, 0, 0)))

    # Row 2: VFD
    front_cut("VFD cut", 0, 23, 104, 17)
    P(box("VFD glass", mm(102, 4, 15), mm(0, -132.5, 23), M["black_gloss"], c))
    P(text("VFD text", "DVD   01   00:00", mm(7), mm(0, -134.6, 22.5),
           M["vfd"], c, rot=(math.pi / 2, 0, 0)))

    # Row 2: Intella Key slot
    front_cut("Key cut", 64, 24, 16, 6)
    P(box("Key slot", mm(15, 4, 5), mm(64, -130.5, 24), M["black"], c))
    P(box("Key tongue", mm(11, 1.2, 1.6), mm(64, -133.0, 23.4), M["contact"], c))
    P(text("Key label", "KEY", mm(3.5), mm(64, FRONT - 0.1, 15),
           M["print_dark"], c, rot=(math.pi / 2, 0, 0)))

    # Row 2: power button with LED ring
    P(cylinder("Power LED ring", mm(9.2), mm(2), mm(150, FRONT - 0.6, 24),
               M["led_green"], c, rot=(math.pi / 2, 0, 0)))
    P(cylinder("Power button", mm(7.6), mm(4), mm(150, FRONT - 2, 24),
               M["alu"], c, bevel=mm(0.8), rot=(math.pi / 2, 0, 0)))
    P(text("Power label", "POWER", mm(3), mm(150, FRONT - 0.1, 11.5),
           M["print_dark"], c, rot=(math.pi / 2, 0, 0)))

    # Top: vent grille and embossed wordmark
    P(box("Vent well", mm(220, 100, 1.4), mm(0, 72, 78.3), M["black"], c))
    me = bpy.data.meshes.new("Vent fins")
    bm = bmesh.new()
    for i in range(41):
        g = bmesh.ops.create_cube(bm, size=1.0)
        bmesh.ops.scale(bm, vec=mm(2.4, 96, 1.6), verts=g["verts"])
        bmesh.ops.translate(bm, vec=mm(-104 + i * 5.2, 72, 79.0), verts=g["verts"])
    bm.to_mesh(me)
    bm.free()
    P(link("Vent fins", me, M["graphite"], c))
    P(text("Top wordmark", "intella", mm(13), mm(-168, -100, 78.0),
           M["graphite_gloss"], c, align="LEFT", extrude=mm(0.4)))
    P(text("Top model", "TANDEM", mm(5), mm(168, -104, 78.0),
           M["graphite_gloss"], c, align="RIGHT", extrude=mm(0.4)))

    # Rear panel: hi-fi style jacks, Bay B port window, AC inlet
    rear = 140.0
    rr = (math.pi / 2, 0, math.pi)
    fr = (-math.pi / 2, 0, 0)  # cylinders pointing out of the rear face

    def label(name, s, x, z, size=2.8):
        P(text(name, s, mm(size), mm(x, rear + 0.1, z), M["print_light"], c, rot=rr))

    def rca(name, x, z, ring):
        P(cylinder(name + " ring", mm(4.6), mm(1.2), mm(x, rear + 0.6, z), ring, c, rot=fr, segs=48))
        P(cylinder(name + " barrel", mm(3.3), mm(7), mm(x, rear + 3.5, z), M["alu"], c, rot=fr, segs=48))
        P(cylinder(name + " pin", mm(1.3), mm(7.2), mm(x, rear + 3.6, z), M["black"], c, rot=fr, segs=24))

    jack = {
        "yellow": material("Jack yellow", (0.85, 0.65, 0.05), rough=0.4),
        "white": material("Jack white", (0.85, 0.85, 0.85), rough=0.4),
        "red": material("Jack red", (0.75, 0.06, 0.05), rough=0.4),
        "green": material("Jack green", (0.06, 0.55, 0.15), rough=0.4),
        "blue": material("Jack blue", (0.05, 0.18, 0.7), rough=0.4),
        "orange": material("Jack orange", (0.9, 0.38, 0.05), rough=0.4),
    }

    # Cooling fan
    P(cylinder("Fan grille", mm(27), mm(1.5), mm(-145, rear + 0.3, 44), M["black"], c, rot=fr))
    for i, z in enumerate(range(22, 67, 5)):
        half = math.sqrt(max(0.0, 26.0 ** 2 - (z - 44) ** 2))
        if half > 2:
            P(box(f"Fan bar {i}", mm(2 * half, 1.0, 1.6), mm(-145, rear + 1.2, z), M["graphite"], c))

    # Analog video
    rca("Composite", -102, 34, jack["yellow"])
    label("Composite label", "VIDEO", -102, 45)
    P(cylinder("S-Video", mm(4.8), mm(3), mm(-86, rear + 1.5, 34), M["black"], c, rot=fr, segs=48))
    P(cylinder("S-Video shell", mm(5.4), mm(1), mm(-86, rear + 0.4, 34), M["alu"], c, rot=fr, segs=48))
    label("S-Video label", "S-VIDEO", -86, 45)
    for name, x, col in (("Y", -68, "green"), ("Pb", -55, "blue"), ("Pr", -42, "red")):
        rca("Component " + name, x, 34, jack[col])
        label("Component " + name + " label", name, x, 45)
    label("Component title", "COMPONENT  480p / 720p / 1080i", -55, 52, size=2.4)
    P(box("Video panel", mm(80, 0.4, 32), mm(-72, rear + 0.2, 40), M["alu_dark"], c))

    # Audio
    rca("Audio L", -20, 34, jack["white"])
    rca("Audio R", -7, 34, jack["red"])
    label("Audio label", "L   AUDIO   R", -13.5, 45)
    rca("Coaxial", 12, 34, jack["orange"])
    label("Coax label", "COAXIAL", 12, 45)
    P(box("Optical", mm(9, 3, 9), mm(28, rear + 1.5, 34), M["black"], c, bevel=mm(0.6)))
    P(box("Optical shutter", mm(5, 0.6, 5), mm(28, rear + 3.1, 34), M["graphite_gloss"], c))
    label("Optical label", "OPTICAL", 28, 45)
    label("Digital title", "DIGITAL AUDIO OUT", 20, 52, size=2.4)
    P(box("Audio panel", mm(62, 0.4, 32), mm(10, rear + 0.2, 40), M["alu_dark"], c))

    # Bay B port window (modules expose their own jacks here)
    P(box("Bay B window", mm(64, 2, 30), mm(86, rear + 0.6, 42), M["satin"], c, bevel=mm(1)))
    P(box("Bay B window grip", mm(20, 1.0, 3), mm(86, rear + 1.8, 32), M["black"], c, bevel=mm(0.4)))
    label("Bay B window label", "BAY B PORTS", 86, 47, size=3.2)
    label("Bay B window note", "MODULE CONNECTIONS", 86, 42, size=2.2)

    # Power
    P(box("AC inlet", mm(26, 3, 18), mm(155, rear + 1.0, 36), M["black"], c, bevel=mm(1.2)))
    P(box("AC pins", mm(14, 1, 6), mm(155, rear + 2.6, 36), M["graphite"], c))
    label("AC label", "AC IN", 155, 50)
    P(box("Rating plate", mm(70, 0.4, 12), mm(20, rear + 0.2, 15), M["alu_dark"], c))
    P(text("Rating text", "INTELLA TANDEM   MODEL IT-1000", mm(2.6), mm(20, rear + 0.5, 17),
           M["print_dark"], c, rot=rr))
    P(text("Rating text 2", "AC 100-240V  50/60Hz  95W", mm(2.4), mm(20, rear + 0.5, 12.5),
           M["print_dark"], c, rot=rr))

    # Feet
    for x in (-160, 160):
        for y in (-110, 115):
            P(cylinder("Foot", mm(9), mm(6), mm(x, y, 3), M["rubber"], c, bevel=mm(1.5)))

    finalize(parts)
    return c


# --------------------------------------------------------------------------
# Controller
# --------------------------------------------------------------------------
#
# Styled to match the console: chamfered graphite shell with a brushed
# aluminium faceplate. D-pad and square I-IV face keys up top, sticks low and
# symmetric with knurled aluminium skirts like hi-fi knobs. The twist: a
# 96 x 64 pixel monochrome LCD set flush in the faceplate, driven by the game.

LCD_W, LCD_H = 96, 64

FONT = {
    "0": ["111", "101", "101", "101", "111"], "1": ["010", "110", "010", "010", "111"],
    "2": ["111", "001", "111", "100", "111"], "3": ["111", "001", "111", "001", "111"],
    "4": ["101", "101", "111", "001", "001"], "5": ["111", "100", "111", "001", "111"],
    "6": ["111", "100", "111", "101", "111"], "7": ["111", "001", "010", "010", "010"],
    "8": ["111", "101", "111", "101", "111"], "9": ["111", "101", "111", "001", "111"],
    "L": ["100", "100", "100", "100", "111"], "A": ["010", "101", "111", "101", "101"],
    "P": ["110", "101", "110", "100", "100"], "K": ["101", "110", "100", "110", "101"],
    "M": ["101", "111", "111", "101", "101"], "H": ["101", "101", "111", "101", "101"],
    "O": ["111", "101", "101", "101", "111"], "S": ["111", "100", "111", "001", "111"],
    "R": ["110", "101", "110", "101", "101"],
    "/": ["001", "001", "010", "100", "100"], " ": ["000"] * 5, ":": ["000", "010", "000", "010", "000"],
    "'": ["010", "010", "000", "000", "000"], ".": ["000", "000", "000", "000", "010"],
}


def lcd_image():
    """Draw a racer HUD on the LCD: lap, speed, position, best time, rev bar."""
    on = np.zeros((LCD_H, LCD_W), dtype=bool)

    def put(s, x, y, scale=1):
        for ch in s:
            glyph = FONT[ch]
            for gy, row in enumerate(glyph):
                for gx, bit in enumerate(row):
                    if bit == "1":
                        on[y + gy * scale:y + (gy + 1) * scale, x + gx * scale:x + (gx + 1) * scale] = True
            x += 4 * scale

    put("LAP 2/3", 2, 2)
    put("POS 1", 74, 2)
    on[9, :] = True
    put("142", 4, 14, scale=4)
    put("KM/H", 56, 30)
    put("1'32.4", 56, 16)
    on[45, 2:94] = on[56, 2:94] = True
    on[45:57, 2] = on[45:57, 93] = True
    for i in range(18):
        if i < 13:
            on[47:55, 4 + i * 5:8 + i * 5] = True
    put("RPM", 2, 59)

    bg = np.array([0.42, 0.50, 0.34])
    fg = np.array([0.04, 0.06, 0.04])
    rgb = np.where(on[..., None], fg, bg)
    rgba = np.concatenate([rgb, np.ones((LCD_H, LCD_W, 1))], axis=2)
    img = bpy.data.images.new("Controller LCD", LCD_W, LCD_H)
    img.pixels.foreach_set(np.flipud(rgba).astype(np.float32).ravel())
    img.pack()
    return img


# Top-view outline, right half (x, y): chamfered and faceted, no blobs.
OUTLINE_RIGHT = [
    (0, 46), (52, 46), (66, 42), (76, 31), (80, 12), (80, -18), (76, -46),
    (68, -64), (56, -71), (46, -67), (38, -52), (28, -36), (16, -29), (0, -29),
]

# Side profile (y, z): flat deck on top, grips angling down at the back.
SIDE_PROFILE = [
    (52, 6), (52, 21), (48, 26), (-22, 26), (-76, 13), (-76, 2), (-62, -7),
    (-34, -3), (10, 0), (40, 0), (50, 2),
]

# Aluminium faceplate outline on the flat deck (x, y), right half.
PLATE_RIGHT = [(0, 43), (54, 43), (64, 38), (70, 28), (70, -12), (64, -20), (0, -20)]


def prism_xy(name, pts, z0, z1, c):
    bm = bmesh.new()
    face = bm.faces.new([bm.verts.new(mm(x, y, z0)) for x, y in pts])
    ext = bmesh.ops.extrude_face_region(bm, geom=[face])
    bmesh.ops.translate(bm, vec=mm(0, 0, z1 - z0),
                        verts=[v for v in ext["geom"] if isinstance(v, bmesh.types.BMVert)])
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    return link(name, me, None, c)


def prism_yz(name, pts, x0, x1, c):
    bm = bmesh.new()
    face = bm.faces.new([bm.verts.new(mm(x0, y, z)) for y, z in pts])
    ext = bmesh.ops.extrude_face_region(bm, geom=[face])
    bmesh.ops.translate(bm, vec=mm(x1 - x0, 0, 0),
                        verts=[v for v in ext["geom"] if isinstance(v, bmesh.types.BMVert)])
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    return link(name, me, None, c)


def mirrored(right):
    return right + [(-x, y) for x, y in reversed(right[1:-1])]


def controller_shell(c):
    """Intersect a top-view prism with a side-profile prism, then chamfer."""
    shell = prism_xy("Controller shell", mirrored(OUTLINE_RIGHT), -20, 40, c)
    shell.data.materials.append(M["graphite"])
    side = prism_yz("Shell profile", SIDE_PROFILE, -100, 100, c)
    b = shell.modifiers.new("Profile", "BOOLEAN")
    b.operation = "INTERSECT"
    b.object = side
    b.solver = "EXACT"
    side.hide_render = side.hide_viewport = True
    bev = shell.modifiers.new("Chamfer", "BEVEL")
    bev.width = mm(2.2)
    bev.segments = 2
    bev.limit_method = "ANGLE"
    bev.angle_limit = math.radians(25)
    return shell


def knurled_ring(name, r, depth, loc, c, teeth=60):
    me = bpy.data.meshes.new(name)
    bm = bmesh.new()
    bmesh.ops.create_cone(bm, cap_ends=True, segments=teeth * 2, radius1=r, radius2=r, depth=depth)
    for v in bm.verts:
        a = math.atan2(v.co.y, v.co.x)
        k = round(a / (math.pi / teeth))
        if k % 2:
            v.co.x *= 0.93
            v.co.y *= 0.93
    bm.to_mesh(me)
    bm.free()
    return link(name, me, M["alu"], c, loc=loc)


def build_controller():
    c = collection("Controller")
    shell = controller_shell(c)
    parts = [shell]
    P = parts.append
    TOP = 26.0          # z of the flat deck
    PT = TOP + 1.2      # z of the faceplate's top surface

    plate = prism_xy("Faceplate", mirrored(PLATE_RIGHT), TOP - 0.2, PT, c)
    plate.data.materials.append(M["alu"])
    add_bevel(plate, mm(0.5), segments=2)
    P(plate)

    # LCD, flush in the faceplate like the console's display
    P(cut(plate, box("LCD cut", mm(40, 24, 6), mm(0, 28, TOP), None, c)))
    P(box("LCD frame", mm(40, 24, 1.2), mm(0, 28, TOP + 0.4), M["black_gloss"], c))
    scr = bpy.data.meshes.new("LCD screen")
    bm = bmesh.new()
    bm.loops.layers.uv.new("UVMap")
    bmesh.ops.create_grid(bm, x_segments=1, y_segments=1, size=0.5, calc_uvs=True)
    bmesh.ops.scale(bm, vec=mm(33, 22, 1), verts=bm.verts)
    bm.to_mesh(scr)
    bm.free()
    lcd_mat = material("LCD", (0.42, 0.5, 0.34), rough=0.3, image=lcd_image(), estr=0.35)
    P(link("LCD screen", scr, lcd_mat, c, loc=mm(0, 28, TOP + 1.05)))

    # D-pad, upper left: a single cross cap in a chamfered well
    x, y = -42, 24
    P(cut(plate, cylinder("D-pad cut", mm(14), mm(6), mm(x, y, TOP), None, c, segs=8)))
    P(cylinder("D-pad well", mm(14), mm(1.0), mm(x, y, TOP + 0.3), M["black"], c, segs=8))
    cross = [(4, 12), (4, 4), (12, 4), (12, -4), (4, -4), (4, -12), (-4, -12), (-4, -4),
             (-12, -4), (-12, 4), (-4, 4), (-4, 12)]
    dp = prism_xy("D-pad", [(x + px, y + py) for px, py in cross], TOP + 0.5, PT + 2.2, c)
    dp.data.materials.append(M["graphite_gloss"])
    add_bevel(dp, mm(0.8), segments=2)
    P(dp)

    # Face buttons, upper right: square keycaps marked I-IV
    cols = (M["btn_teal"], M["btn_amber"], M["btn_coral"], M["btn_violet"])
    for (dx, dy), num, col in zip(((0, 10.5), (10.5, 0), (0, -10.5), (-10.5, 0)),
                                  ("I", "II", "III", "IV"), cols):
        bx, by = 42 + dx, 24 + dy
        P(cut(plate, box("Key cut", mm(9.4, 9.4, 6), mm(bx, by, TOP), None, c)))
        P(box("Face key", mm(8.4, 8.4, 3.4), mm(bx, by, PT + 0.4), M["black_gloss"], c,
              bevel=mm(0.9)))
        P(text("Face key glyph", num, mm(3.6), mm(bx, by, PT + 2.12), col, c, extrude=mm(0.05)))

    # Sticks, low and symmetric: rubber caps on knurled aluminium skirts
    for name, x in (("Left stick", -26), ("Right stick", 26)):
        y = -6
        P(cut(plate, cylinder(name + " cut", mm(13.5), mm(6), mm(x, y, TOP), None, c)))
        P(cylinder(name + " well", mm(13.5), mm(1), mm(x, y, TOP + 0.2), M["black"], c))
        P(cylinder(name + " shaft", mm(4.2), mm(6), mm(x, y, TOP + 3), M["black"], c))
        P(knurled_ring(name + " skirt", mm(11), mm(3.2), mm(x, y, TOP + 6.4), c))
        P(cylinder(name + " cap", mm(9.6), mm(1.6), mm(x, y, TOP + 8.6), M["rubber"], c, bevel=mm(0.6)))

    # Menu / Start: slim transport-style buttons between the sticks
    for name, sx in (("Menu", -8), ("Start", 8)):
        P(cut(plate, box(name + " cut", mm(9, 4, 6), mm(sx, 8, TOP), None, c)))
        P(box(name, mm(8, 3, 2.6), mm(sx, 8, PT), M["graphite_gloss"], c, bevel=mm(0.7)))
        P(text(name + " label", name.upper(), mm(2.2), mm(sx, 3.4, PT + 0.02), M["print_dark"], c))

    P(text("Controller logo", "intella", mm(4.4), mm(0, -14, PT + 0.02), M["print_dark"], c))

    # Shoulders: chamfered bumpers on the front edge, analog triggers below
    for side in (-1, 1):
        bx = 50 * side
        P(box("Bumper", mm(30, 7, 6), mm(bx, 47.5, 21.5), M["graphite_gloss"], c, bevel=mm(1.5)))
        P(box("Trigger", mm(22, 8, 13), mm(bx, 49, 9), M["black"], c, bevel=mm(2),
              rot=(math.radians(22), 0, 0)))

    # Cable
    cu = bpy.data.curves.new("Cable", "CURVE")
    cu.dimensions = "3D"
    cu.bevel_depth = mm(2.2)
    cu.bevel_resolution = 4
    sp = cu.splines.new("BEZIER")
    pts = [mm(0, 45, 12), mm(0, 85, 4), mm(-30, 150, -4)]
    sp.bezier_points.add(len(pts) - 1)
    for bp, co in zip(sp.bezier_points, pts):
        bp.co = co
        bp.handle_left_type = bp.handle_right_type = "AUTO"
    tmp = bpy.data.objects.new("Cable curve", cu)
    c.objects.link(tmp)
    bpy.context.view_layer.update()
    dg = bpy.context.evaluated_depsgraph_get()
    cme = bpy.data.meshes.new_from_object(tmp.evaluated_get(dg))
    bpy.data.objects.remove(tmp)
    P(link("Cable", cme, M["black"], c))

    finalize(parts)
    for o in list(c.objects):
        if o.name.startswith("Shell profile"):
            bpy.data.objects.remove(o)
    parts = list(c.objects)

    # Rest on the floor
    low = min((o.matrix_world @ v.co).z for o in parts for v in o.data.vertices)
    for o in parts:
        o.location.z -= low
    return c


# --------------------------------------------------------------------------
# Studio, cameras, renders, export
# --------------------------------------------------------------------------

def studio():
    c = collection("Studio")
    # Floor-to-wall sweep
    prof = [(-4.0, 0.0), (1.0, 0.0)]
    for i in range(1, 17):
        a = i / 16 * math.pi / 2
        prof.append((1.0 + 0.6 * math.sin(a), 0.6 - 0.6 * math.cos(a)))
    prof.append((1.6, 4.0))
    bm = bmesh.new()
    rows = [[bm.verts.new((x, y, z)) for (y, z) in prof] for x in (-5.0, 5.0)]
    for i in range(len(prof) - 1):
        bm.faces.new((rows[0][i], rows[1][i], rows[1][i + 1], rows[0][i + 1]))
    for f in bm.faces:
        f.smooth = True
    me = bpy.data.meshes.new("Backdrop")
    bm.to_mesh(me)
    bm.free()
    link("Backdrop", me, M["backdrop"], c)

    def area(name, loc, energy, size, target=(0, 0, 0.04), color=(1, 1, 1)):
        ld = bpy.data.lights.new(name, "AREA")
        ld.energy = energy
        ld.size = size
        ld.color = color
        o = bpy.data.objects.new(name, ld)
        c.objects.link(o)
        o.location = loc
        o.rotation_euler = (Vector(target) - Vector(loc)).to_track_quat("-Z", "Y").to_euler()

    area("Key", (-1.2, -1.4, 1.6), 50, 1.4, color=(1.0, 0.97, 0.92))
    area("Fill", (1.6, -0.9, 0.7), 15, 1.8, color=(0.9, 0.95, 1.0))
    area("Rim", (0.5, 1.3, 1.1), 80, 1.0)
    area("Top", (0, -0.2, 2.0), 18, 2.5)

    world = bpy.data.worlds.new("World")
    SCENE.world = world
    try:
        world.use_nodes = True
    except AttributeError:
        pass
    world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.02, 0.02, 0.024, 1)


def camera(name, loc, target, lens):
    cd = bpy.data.cameras.new(name)
    cd.lens = lens
    cd.dof.use_dof = True
    cd.dof.aperture_fstop = 8.0
    cd.dof.focus_distance = (Vector(target) - Vector(loc)).length
    o = bpy.data.objects.new(name, cd)
    SCENE.collection.objects.link(o)
    o.location = loc
    o.rotation_euler = (Vector(target) - Vector(loc)).to_track_quat("-Z", "Y").to_euler()
    return o


def show(colls, visible):
    for coll in colls:
        coll.hide_render = coll not in visible


def render(cam, path, visible, colls):
    show(colls, visible)
    SCENE.camera = cam
    SCENE.render.filepath = path
    bpy.ops.render.render(write_still=True)
    print("rendered", path, flush=True)


def export_glb(coll, path):
    bpy.ops.object.select_all(action="DESELECT")
    for o in coll.all_objects:
        o.select_set(True)
    bpy.ops.export_scene.gltf(filepath=path, export_format="GLB", use_selection=True)
    print("exported", path, flush=True)


def main():
    os.makedirs(OUT, exist_ok=True)
    console = build_console()
    controller = build_controller()
    studio()
    ctrl_offset = Vector(mm(285, -190, 0))
    for o in controller.objects:
        o.location += ctrl_offset
        o.rotation_euler.z += 0

    bpy.context.view_layer.update()
    bpy.ops.wm.save_as_mainfile(filepath=os.path.join(OUT, "tandem.blend"))

    # Export each model at the origin
    for o in controller.objects:
        o.location -= ctrl_offset
    export_glb(console, os.path.join(OUT, "tandem_console.glb"))
    export_glb(controller, os.path.join(OUT, "tandem_controller.glb"))
    for o in controller.objects:
        o.location += ctrl_offset

    if NO_RENDER:
        return

    r = SCENE.render
    r.engine = "CYCLES"
    SCENE.cycles.device = "CPU"
    SCENE.cycles.samples = 24 if QUICK else 96
    SCENE.cycles.use_denoising = True
    r.resolution_x, r.resolution_y = (800, 500) if QUICK else (1600, 1000)
    r.image_settings.file_format = "PNG"

    colls = [console, controller]
    cx, cy = ctrl_offset.x, ctrl_offset.y
    shots = [
        ("console_hero", camera("Cam console hero", (-0.55, -0.85, 0.42), (0, -0.01, 0.035), 70), [console]),
        ("console_front", camera("Cam console front", (0, -1.4, 0.07), (0, 0, 0.042), 100), [console]),
        ("console_rear", camera("Cam console rear", (0.55, 0.95, 0.38), (0, 0.03, 0.035), 70), [console]),
        ("controller_hero", camera("Cam controller hero", (cx - 0.26, cy - 0.40, 0.30), (cx, cy + 0.005, 0.01), 75), [controller]),
        ("controller_top", camera("Cam controller top", (cx, cy - 0.04, 0.52), (cx, cy, 0.0), 85), [controller]),
        ("tandem_set", camera("Cam set", (-0.5, -1.15, 0.55), (0.07, -0.06, 0.03), 60), [console, controller]),
    ]
    only = os.environ.get("SHOTS")
    for name, cam, visible in shots:
        if only and name not in only.split(","):
            continue
        render(cam, os.path.join(OUT, f"{name}.png"), visible, colls)
    show(colls, colls)


if __name__ == "__main__":
    main()
