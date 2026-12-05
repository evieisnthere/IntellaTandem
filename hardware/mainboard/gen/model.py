"""The data model the board is described in: parts with pin->net maps."""

import kicadlib as kl


class Part:
    def __init__(self, ref, lib_id, value, sheet, pins, footprint=None, fields=None, nc=(),
                 near=None, datasheet=None, dnp=False, in_bom=True):
        self.ref, self.lib_id, self.value, self.sheet = ref, lib_id, value, sheet
        self.pins = dict(pins)
        self.nc = set(nc)
        self.near = near
        self.fields = dict(fields or {})
        self.datasheet = datasheet
        self.dnp, self.in_bom = dnp, in_bom
        self.uuids = {}
        sym = kl.symbol(lib_id)
        self.footprint = footprint or kl.prop(sym, "Footprint")
        self._pins = kl.pins(sym)

    def net_of(self, pin):
        if pin.number in self.pins:
            return self.pins[pin.number]
        if pin.name in self.pins:
            return self.pins[pin.name]
        return None

    def check(self):
        """Every pin is either on a net or listed as no-connect, and every
        key in the pin map names a real pin."""
        problems = []
        numbers = {p.number for p in self._pins}
        names = {p.name for p in self._pins}
        for k in self.pins:
            if k not in numbers and k not in names:
                problems.append(f"{self.ref}: no pin {k!r}")
        for p in self._pins:
            if self.net_of(p) is None and p.number not in self.nc and p.name not in self.nc and "*" not in self.nc:
                problems.append(f"{self.ref}: pin {p.number} ({p.name}) unconnected")
        return problems

    def pad_nets(self):
        out = {}
        for p in self._pins:
            n = self.net_of(p)
            if n is not None:
                out[p.number] = n
        return out


class Design:
    def __init__(self, rev, date):
        self.rev, self.date = rev, date
        self.parts = []
        self.sheets = []
        self.power_nets = []
        self.needs_flag = set()
        self.global_nets = set()
        self.notes = []
        self.counters = {}
        self.sheet = None

    def use_sheet(self, name, file, paper="A3"):
        self.sheets.append((name, file, paper))
        self.sheet = name

    def next_ref(self, prefix):
        self.counters[prefix] = self.counters.get(prefix, 0) + 1
        return f"{prefix}{self.counters[prefix]}"

    def add(self, prefix, lib_id, value, pins, **kw):
        ref = kw.pop("ref", None)
        p = Part(ref or prefix, lib_id, value, kw.pop("sheet", self.sheet), pins, **kw)
        p.auto = ref is None
        self.parts.append(p)
        return p

    def finish(self):
        """Numbers the auto-referenced parts in order, skipping the refs
        given explicitly (connectors, ICs that other parts sit near)."""
        taken = {p.ref for p in self.parts if not p.auto}
        for p in self.parts:
            if p.auto:
                prefix = p.ref
                while True:
                    ref = self.next_ref(prefix)
                    if ref not in taken:
                        break
                p.ref, p.auto = ref, False
                taken.add(ref)

    # passives ---------------------------------------------------------
    def R(self, value, a, b, size="0402", **kw):
        fp = f"Resistor_SMD:R_{size}_{ {'0402': '1005', '0603': '1608', '0805': '2012', '1206': '3216'}[size]}Metric"
        return self.add("R", "Device:R", value, {"1": a, "2": b}, footprint=fp, **kw)

    def C(self, value, a, b, size="0402", **kw):
        fp = f"Capacitor_SMD:C_{size}_{ {'0402': '1005', '0603': '1608', '0805': '2012', '1206': '3216', '1210': '3225'}[size]}Metric"
        return self.add("C", "Device:C", value, {"1": a, "2": b}, footprint=fp, **kw)

    def LED(self, value, anode, cathode, **kw):
        return self.add("D", "Device:LED", value, {"A": anode, "K": cathode},
                        footprint="LED_SMD:LED_0603_1608Metric", **kw)

    def decouple(self, net, values, near=None, size_for=None):
        for v in values:
            size = "0402" if v in ("100n", "1u", "10n", "4.7n", "22n", "2.2n", "100p", "15p") else \
                   ("0805" if v in ("10u", "4.7u", "2.2u") else "1206")
            if size_for:
                size = size_for
            self.C(v, net, "GND", size=size, near=near)

    def check(self):
        problems = []
        refs = set()
        for p in self.parts:
            if p.ref in refs:
                problems.append(f"duplicate ref {p.ref}")
            refs.add(p.ref)
            problems += p.check()
            if not p.footprint:
                problems.append(f"{p.ref}: no footprint")
        nets = {}
        for p in self.parts:
            for pad, n in p.pad_nets().items():
                nets.setdefault(n, []).append(f"{p.ref}.{pad}")
        for n, nodes in nets.items():
            if len({x.split('.')[0] for x in nodes}) < 2 and n not in self.power_nets:
                problems.append(f"net {n} only touches {nodes}")
        return problems, nets
