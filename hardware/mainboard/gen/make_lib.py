"""Copies the Raspberry Pi parts this board needs from the CM5 IO Board
KiCad design (Raspberry Pi Ltd publishes it for use in your own designs)
into lib/Tandem.kicad_sym and lib/Tandem.pretty.

usage: python3 make_lib.py /path/to/unzipped/CM5IO-design
"""
import os
import shutil
import sys

import sexp
from sexp import Sym

SYMBOLS = ["ComputeModule5-CM5", "MagJack-A70-112-331N126", "Bus_M.2_Socket_M", "AP2553W6",
           "AP3441SHE-7B", "RT9742SNGV", "RT9742GGJ5", "TPD4EUSB30", "HDMI_A_1.4"]
FOOTPRINTS = ["Raspberry-Pi-5-Compute-Module", "TRJG0926HENL", "M.2 M Key socket",
              "SDCARD_MOLEX_503398-1892", "EDAC 690-019-298-412", "L_Bourns_SRP5030CC",
              "MountingHole_2.7mm_M2.5_DIN965"]
RENAME_FP = {"M.2 M Key socket": "M.2_M_Key_Socket", "EDAC 690-019-298-412": "HDMI_EDAC_690-019-298-412"}

src = sys.argv[1]
out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "lib")
os.makedirs(os.path.join(out, "Tandem.pretty"), exist_ok=True)
tree = sexp.parse(open(os.path.join(src, "CM5IO.kicad_sym")).read())
syms = {x[1]: x for x in sexp.find_all(tree, "symbol")}
lib = [Sym("kicad_symbol_lib"), [Sym("version"), 20241209], [Sym("generator"), "tandem_make_lib"],
       [Sym("generator_version"), "1.0"]]
for name in SYMBOLS:
    s = syms[name]
    # fix: the CM5IO AP2553W6 symbol types its GND pin power_out, which
    # makes ERC see two outputs fighting on GND
    for sub in sexp.find_all(s, "symbol"):
        for p in sexp.find_all(sub, "pin"):
            if sexp.find(p, "name")[1] == "GND" and p[1] == "power_out":
                p[1] = Sym("power_in")
    for p in sexp.find_all(s, "property"):
        if p[1] == "Footprint" and p[2].startswith("CM5IO:"):
            fp = p[2].split(":", 1)[1]
            p[2] = "Tandem:" + RENAME_FP.get(fp, fp)
    lib.append(s)
open(os.path.join(out, "Tandem.kicad_sym"), "w").write(sexp.dump(lib) + "\n")
for fp in FOOTPRINTS:
    new = RENAME_FP.get(fp, fp)
    text = open(os.path.join(src, "CM5IO.pretty", fp + ".kicad_mod")).read()
    t = sexp.parse(text)
    t[1] = new
    # 3D models live with the manufacturers; renders look them up in models/
    for m in sexp.find_all(t, "model"):
        m[1] = "${KIPRJMOD}/models/" + os.path.basename(m[1].replace("\\", "/"))
    open(os.path.join(out, "Tandem.pretty", new + ".kicad_mod"), "w").write(sexp.dump(t) + "\n")
print("symbols", len(SYMBOLS), "footprints", len(FOOTPRINTS))
