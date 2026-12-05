"""A small S-expression reader and writer for KiCad files."""

import re

_TOKEN = re.compile(r'\s*(?:(\()|(\))|("(?:[^"\\]|\\.)*")|([^\s()"]+))', re.S)


class Sym(str):
    """A bare (unquoted) atom."""


def parse(text):
    stack, cur = [], []
    pos = 0
    n = len(text)
    while pos < n:
        m = _TOKEN.match(text, pos)
        if not m:
            if text[pos:].strip() == "":
                break
            raise ValueError(f"bad s-expression at {pos}: {text[pos:pos+40]!r}")
        pos = m.end()
        if m.group(1):
            stack.append(cur)
            cur = []
        elif m.group(2):
            done = cur
            cur = stack.pop()
            cur.append(done)
        elif m.group(3) is not None:
            s = m.group(3)[1:-1]
            cur.append(s.replace('\\"', '"').replace("\\\\", "\\").replace("\\n", "\n"))
        else:
            cur.append(Sym(m.group(4)))
    assert not stack, "unbalanced"
    return cur[0] if len(cur) == 1 else cur


def q(s):
    s = str(s).replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")
    return f'"{s}"'


def dump(e, indent=0):
    """Writes an expression; lists become (...), Sym bare, str quoted, numbers plain."""
    if isinstance(e, list):
        if not e:
            return "()"
        simple = all(not isinstance(x, list) for x in e)
        parts = [dump(x, indent + 1) for x in e]
        if simple or len(e) <= 2 and not any(isinstance(x, list) and len(x) > 3 for x in e):
            return "(" + " ".join(parts) + ")"
        pad = "\n" + "  " * (indent + 1)
        return "(" + parts[0] + "".join(pad + p for p in parts[1:]) + "\n" + "  " * indent + ")"
    if isinstance(e, Sym):
        return str(e)
    if isinstance(e, bool):
        return "yes" if e else "no"
    if isinstance(e, float):
        s = f"{e:.4f}".rstrip("0").rstrip(".")
        return "0" if s in ("-0", "") else s
    if isinstance(e, int):
        return str(e)
    return q(e)


def find(e, key):
    """First child list whose head is `key`."""
    for x in e:
        if isinstance(x, list) and x and x[0] == key:
            return x
    return None


def find_all(e, key):
    return [x for x in e if isinstance(x, list) and x and x[0] == key]
