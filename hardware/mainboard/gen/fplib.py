"""Footprint lookup shared by the PCB builder (runs under KiCad's python)."""
import os

STOCK = "/usr/share/kicad/footprints"
HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = {"Tandem": os.path.join(HERE, "..", "lib", "Tandem.pretty")}


def lib_path(fpid):
    lib, name = fpid.split(":", 1)
    return (PROJECT.get(lib) or os.path.join(STOCK, lib + ".pretty")), name
