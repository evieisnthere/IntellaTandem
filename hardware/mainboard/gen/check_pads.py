"""Every symbol pin needs a footprint pad with the same number."""
import pcbnew
import fplib
from design import D

bad = 0
for p in D.parts:
    if not p.footprint:
        continue
    path, name = fplib.lib_path(p.footprint)
    fp = pcbnew.FootprintLoad(path, name)
    if fp is None:
        print("MISSING FOOTPRINT", p.ref, p.footprint); bad += 1; continue
    pads = {pad.GetNumber() for pad in fp.Pads()}
    pins = {pin.number for pin in p._pins}
    missing = pins - pads
    extra = {x for x in pads - pins if x}
    if missing or extra:
        print(f"{p.ref:5} {p.footprint:60} missing={sorted(missing)} extra={sorted(extra)}")
        bad += 1
print("parts with pad issues:", bad)
