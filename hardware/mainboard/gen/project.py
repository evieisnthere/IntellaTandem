"""Writes the .kicad_pro (net classes, design rules) and library tables."""
import json
import os

# JLCPCB 4-layer, 1.6 mm, JLC04161H-7628 stackup. Impedance-controlled
# widths below come from JLC's calculator for that stackup (outer layers,
# reference plane In1): verify against the fab's current numbers.
NETCLASSES = [
    {"name": "Default", "track_width": 0.2, "clearance": 0.15, "via_diameter": 0.6, "via_drill": 0.3,
     "diff_pair_width": 0.2, "diff_pair_gap": 0.2},
    {"name": "Power", "track_width": 0.8, "clearance": 0.2, "via_diameter": 0.8, "via_drill": 0.4,
     "diff_pair_width": 0.2, "diff_pair_gap": 0.2},
    {"name": "Power12", "track_width": 1.5, "clearance": 0.3, "via_diameter": 0.8, "via_drill": 0.4,
     "diff_pair_width": 0.2, "diff_pair_gap": 0.2},
    # 100 ohm differential (HDMI, USB 3, PCIe, Ethernet)
    {"name": "Diff100", "track_width": 0.18, "clearance": 0.2, "via_diameter": 0.6, "via_drill": 0.3,
     "diff_pair_width": 0.18, "diff_pair_gap": 0.2},
    # 90 ohm differential (USB 2)
    {"name": "Diff90", "track_width": 0.22, "clearance": 0.2, "via_diameter": 0.6, "via_drill": 0.3,
     "diff_pair_width": 0.22, "diff_pair_gap": 0.17},
]


def classify(net):
    if net in ("+12V", "VIN_RAW"):
        return "Power12"
    if net in ("+5V", "+3V3_M2", "BUCK5_SW", "M2_LX") or net.startswith("VBUS_"):
        return "Power"
    if any(net.startswith(p) for p in ("HDMI_D", "HDMI_CK", "BAYA_SS", "KEY_SS", "PCIE_RX", "PCIE_TX",
                                         "PCIE_CLK", "ETH0", "ETH1", "ETH2", "ETH3")):
        return "Diff100"
    if net in ("USB2_P", "USB2_N", "HUB_UP_P", "HUB_UP_N", "SVC_D_P", "SVC_D_N", "BAYA_D_P", "BAYA_D_N",
               "KEY_D_P", "KEY_D_N") or (net[:1] == "P" and net[2:5] == "_D_"):
        return "Diff90"
    return "Default"


def write(out_dir, project, nets):
    classes = []
    for nc in NETCLASSES:
        c = {"bus_width": 12, "clearance": nc["clearance"], "diff_pair_gap": nc["diff_pair_gap"],
             "diff_pair_via_gap": 0.25, "diff_pair_width": nc["diff_pair_width"], "line_style": 0,
             "microvia_diameter": 0.3, "microvia_drill": 0.1, "name": nc["name"], "pcb_color": "rgba(0, 0, 0, 0.000)",
             "priority": 0 if nc["name"] != "Default" else 2147483647, "schematic_color": "rgba(0, 0, 0, 0.000)",
             "track_width": nc["track_width"], "via_diameter": nc["via_diameter"], "via_drill": nc["via_drill"],
             "wire_width": 6}
        classes.append(c)
    assignments = [{"netclass": classify(n), "pattern": n} for n in sorted(nets) if classify(n) != "Default"]
    pro = {
        "board": {"design_settings": {"defaults": {}, "rules": {
            "min_clearance": 0.127, "min_track_width": 0.127, "min_via_diameter": 0.45, "min_through_hole_diameter": 0.2,
            "min_copper_edge_clearance": 0.3, "min_hole_to_hole": 0.25, "min_hole_clearance": 0.2,
            "min_microvia_diameter": 0.2, "min_microvia_drill": 0.1, "min_silk_clearance": 0.0,
            "min_text_height": 0.8, "min_text_thickness": 0.08, "solder_mask_to_copper_clearance": 0.0}}},
        "meta": {"filename": project + ".kicad_pro", "version": 3},
        "net_settings": {"classes": classes, "meta": {"version": 4}, "net_colors": None,
                         "netclass_assignments": None, "netclass_patterns": assignments},
        "schematic": {"legacy_lib_dir": "", "legacy_lib_list": []},
        "sheets": [], "text_variables": {},
    }
    json.dump(pro, open(os.path.join(out_dir, project + ".kicad_pro"), "w"), indent=2)
    open(os.path.join(out_dir, "sym-lib-table"), "w").write(
        '(sym_lib_table\n  (version 7)\n  (lib (name "Tandem")(type "KiCad")(uri "${KIPRJMOD}/lib/Tandem.kicad_sym")(options "")(descr "Raspberry Pi CM5 IO Board parts"))\n)\n')
    open(os.path.join(out_dir, "fp-lib-table"), "w").write(
        '(fp_lib_table\n  (version 7)\n  (lib (name "Tandem")(type "KiCad")(uri "${KIPRJMOD}/lib/Tandem.pretty")(options "")(descr "Raspberry Pi CM5 IO Board parts"))\n)\n')
