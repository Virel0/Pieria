#!/usr/bin/env python3
"""Writes this folder's table files from SMPTE ST 421:2013's text.

Usage: extract.py ST0421.txt ST0421-BBOX.html
  ST0421.txt      `pdftotext -layout` of the standard (clause 11's code tables)
  ST0421-BBOX.html  `pdftotext -bbox` of the pages holding clause 11.9 (the scan tables)

The standard isn't kept in the repository. Each code table is checked to be a prefix code
that fills its code space (or says how much is left), each scan to visit every place once.
"""
import re
import sys
from fractions import Fraction

lines = open(sys.argv[1], encoding="utf-8", errors="replace").read().split("\n")
raw = open(sys.argv[2], encoding="utf-8", errors="replace").read().split("\n")

starts = {}
for i, l in enumerate(lines):
    m = re.match(r"\s*Table (\d+):", l)
    if m and i > 5700:
        starts.setdefault(int(m.group(1)), i)


def body(n):
    """The lines of table n: up to the next table's caption or clause heading."""
    out = []
    for l in lines[starts[n] + 1 : starts.get(n + 1, starts[n] + 400)]:
        if re.match(r"\s*(Table \d+:|1[12]\.\d+(\.\d+)? |Annex)", l) or "Bibliography" in l:
            break
        if "SMPTE" in l:
            continue
        out.append(l)
    return out


def rows(n, group):
    """Table n's rows as tuples of `group` numbers, in the order of their first number."""
    got = []
    for l in body(n):
        l = l.replace("ESCAPE", "-1")
        toks = l.split()
        if not toks or not all(re.fullmatch(r"-?\d+", t) for t in toks):
            continue
        assert len(toks) % group == 0, (n, l)
        for k in range(0, len(toks), group):
            got.append(tuple(int(t) for t in toks[k : k + group]))
    return got


def code_table(n, first=0):
    """(codes, lens) of table n by symbol; an ESCAPE row comes last."""
    got = rows(n, 3)
    esc = [g for g in got if g[0] == -1]
    got = sorted(g for g in got if g[0] != -1)
    assert [g[0] for g in got] == list(range(first, first + len(got))), (n, [g[0] for g in got])
    got += esc
    check_prefix(n, [(g[1], g[2]) for g in got])
    return [g[1] for g in got], [g[2] for g in got]


def check_prefix(n, codes):
    total = Fraction(0)
    seen = set()
    for c, l in codes:
        assert c < (1 << l), (n, c, l)
        total += Fraction(1, 1 << l)
        for k in range(1, l + 1):
            assert (c >> (l - k), k) not in seen, ("prefix", n, c, l)
    for c, l in codes:
        seen.add((c, l))
    for c, l in codes:
        for k in range(1, l):
            assert (c >> (l - k), k) not in seen, ("prefix", n, c, l)
    assert total <= 1, (n, total)
    if total != 1:
        print(f"table {n}: codes fill {total} of the code space", file=sys.stderr)


def fmt(name, ty, vals, doc):
    s = f"/// {doc}\npub(crate) const {name}: [{ty}; {len(vals)}] = [\n"
    line = "   "
    for v in vals:
        t = f" {v},"
        if len(line) + len(t) > 99:
            s += line + "\n"
            line = "   "
        line += t
    return s + line + "\n];\n\n"


def codes_out(name, n, doc, first=0):
    c, l = code_table(n, first)
    ty = "u32" if max(c) > 65535 else "u16"
    return fmt(name + "_CODES", ty, c, doc + f" (table {n}): the codewords by symbol.") + fmt(
        name + "_LENS", "u8", l, f"Table {n}'s codeword lengths."
    )


HEAD = "//! {}\n//!\n//! Written by `extract.py` from SMPTE ST 421:2013's tables; not edited by hand.\n\n"


def write(name, doc, text):
    open(name, "w").write(HEAD.format(doc) + text.rstrip("\n") + "\n")


# Coded block patterns.
t = codes_out("CBPCY_I", 168, "I picture `CBPCY`")
for k in range(4):
    t += codes_out(f"CBPCY_P{k}", 169 + k, f"P and B picture `CBPCY` table {k}")
for k in range(8):
    t += codes_out(f"CBPCY_INTERLACE{k}", 124 + k, f"Interlaced `CBPCY` table {k}, patterns 1 to 63", 1)
write("cbp.rs", "The coded block pattern code tables (clauses 11.2, 11.5 and 11.6).", t)

# DC differentials.
t = ""
for k, nm in enumerate(["LOW_LUMA", "LOW_CHROMA", "HIGH_LUMA", "HIGH_CHROMA"]):
    t += codes_out(f"DC_{nm}", 173 + k, "DC differential, escape last")
write("dc.rs", "The DC differential code tables (clause 11.7).", t)

# AC coding sets: seven tables each.
SETS = [
    ("HIGH_MOTION_INTRA", 177),
    ("HIGH_MOTION_INTER", 184),
    ("LOW_MOTION_INTRA", 191),
    ("LOW_MOTION_INTER", 198),
    ("MID_RATE_INTRA", 205),
    ("MID_RATE_INTER", 212),
    ("HIGH_RATE_INTRA", 219),
    ("HIGH_RATE_INTER", 226),
]
for nm, n in SETS:
    c, l = code_table(n)
    not_last = sorted(rows(n + 1, 3))
    last = sorted(rows(n + 2, 3))
    assert [r[0] for r in not_last + last] == list(range(len(c) - 1)), (n, len(c))
    t = fmt("CODES", "u32" if max(c) > 65535 else "u16", c, f"`ACCOEF` codewords by index, the escape last (table {n}).")
    t += fmt("LENS", "u8", l, "Their lengths.")
    t += fmt("RUNS", "u8", [r[1] for r in not_last + last], f"Each index's run (tables {n + 1} and {n + 2}).")
    t += fmt("LEVELS", "u8", [r[2] for r in not_last + last], "Each index's level.")
    t += f"/// The first index whose coefficient is a block's last.\npub(crate) const START_OF_LAST: usize = {len(not_last)};\n\n"
    for k, (what, by, first) in enumerate(
        [("DELTA_LEVEL", "run", 0), ("DELTA_LEVEL_LAST", "run", 0), ("DELTA_RUN", "level", 1), ("DELTA_RUN_LAST", "level", 1)]
    ):
        r = sorted(rows(n + 3 + k, 2))
        assert [x[0] for x in r] == list(range(first, first + len(r))), (n + 3 + k, r)
        vals = [x[1] for x in r]
        if first:
            vals = [0] + vals
        t += fmt(what, "u8", vals, f"Table {n + 3 + k}, by {by}" + (", none for level 0." if first else "."))
    write(nm.lower() + ".rs", f"The {nm.replace('_', ' ').lower()} AC coding set (clause 11.8).", t)

# Motion vectors.
t = ""
for k in range(4):
    t += codes_out(f"MV_DIFF{k}", 246 + k, f"Progressive motion vector differential table {k}")
write("mv.rs", "The progressive motion vector differential code tables (clause 11.10).", t)
t = ""
for k in range(4):
    t += codes_out(f"MV_ONE_REF{k}", 140 + k, f"One-reference interlace motion vector table {k}")
write("mv_one.rs", "The one-reference interlace motion vector code tables (clause 11.3).", t)
for half in range(2):
    t = ""
    for k in range(4 * half, 4 * half + 4):
        t += codes_out(f"MV_TWO_REF{k}", 132 + k, f"Two-reference interlace motion vector table {k}")
    write(f"mv_two{half}.rs", "Two-reference interlace motion vector code tables (clause 11.3).", t)

# Macroblock modes and block patterns.
t = ""
for k in range(4):
    t += codes_out(f"FOUR_MV_BP{k}", 116 + k, f"4-MV block pattern table {k}")
for k in range(4):
    r = [x for x in rows(120 + k, 4)]
    assert [(x[0], x[1]) for x in r] == [(0, 0), (0, 1), (1, 0), (1, 1)]
    check_prefix(120 + k, [(x[2], x[3]) for x in r])
    t += fmt(f"TWO_MV_BP{k}_CODES", "u16", [x[2] for x in r], f"2-MV block pattern table {k} (table {120 + k}), by top × 2 + bottom.")
    t += fmt(f"TWO_MV_BP{k}_LENS", "u8", [x[3] for x in r], "Its lengths.")
for k in range(8):
    t += codes_out(f"MB_MODE_MIXED{k}", 144 + k, f"Field picture mixed-MV macroblock mode table {k}")
for k in range(8):
    t += codes_out(f"MB_MODE_ONE{k}", 152 + k, f"Field picture 1-MV macroblock mode table {k}")


def frame_modes(n, count):
    got = []
    for l in body(n):
        toks = l.split()
        if len(toks) >= 2 and re.fullmatch(r"\d+", toks[-1]) and re.fullmatch(r"\d+", toks[-2]) and not re.fullmatch(r"\d+", toks[0]):
            got.append((int(toks[-2]), int(toks[-1])))
    assert len(got) == count, (n, got)
    check_prefix(n, got)
    return got


for k in range(4):
    g = frame_modes(160 + k, 15)
    t += fmt(f"FRAME_MODE_FOUR{k}_CODES", "u16", [x[0] for x in g], f"Interlaced frame 4-MV macroblock mode table {k} (table {160 + k}), in the rows' order.")
    t += fmt(f"FRAME_MODE_FOUR{k}_LENS", "u8", [x[1] for x in g], "Its lengths.")
for k in range(4):
    g = frame_modes(164 + k, 9)
    t += fmt(f"FRAME_MODE{k}_CODES", "u16", [x[0] for x in g], f"Interlaced frame non-4-MV macroblock mode table {k} (table {164 + k}), in the rows' order.")
    t += fmt(f"FRAME_MODE{k}_LENS", "u8", [x[1] for x in g], "Its lengths.")
write("modes.rs", "The macroblock mode and motion vector block pattern code tables (clauses 11.1 and 11.4).", t)

# Scans: raw text, two-digit numbers split over two lines.
SCANS = [
    (233, "INTRA_NORMAL", 64), (234, "INTRA_HORIZONTAL", 64), (235, "INTRA_VERTICAL", 64),
    (236, "INTER_8X8", 64), (237, "INTER_8X4", 32), (238, "INTER_4X8", 32), (239, "INTER_4X4", 16),
    (240, "ADVANCED_8X4", 32), (241, "ADVANCED_4X8", 32),
    (242, "INTERLACE_8X8", 64), (243, "INTERLACE_8X4", 32), (244, "INTERLACE_4X8", 32), (245, "INTERLACE_4X4", 16),
]
def scans():
    """Each table's numbers from the words' places: a two-digit number is printed as its
    tens digit right above its units digit."""
    tables = {}
    current = None
    for page in "\n".join(raw).split("<page ")[1:]:
        words = [
            (float(x), float(y), w)
            for x, y, w in re.findall(r'<word xMin="([\d.]+)" yMin="([\d.]+)"[^>]*>([^<]*)</word>', page)
        ]
        # Captions and headings, by height on the page.
        marks = []
        for i, (x, y, w) in enumerate(words):
            if w == "Table" and i + 1 < len(words) and re.fullmatch(r"\d+:", words[i + 1][2]):
                marks.append((y, int(words[i + 1][2][:-1])))
            elif re.fullmatch(r"11\.\d+(\.\d+)?", w) or w == "©":
                marks.append((y, None))
        digits = [(x, y, w) for x, y, w in words if re.fullmatch(r"\d", w)]
        tens = set()
        cells = []
        for x, y, w in digits:
            below = [d for d in digits if abs(d[0] - x) < 1 and 10 < d[1] - y < 13.5]
            if below:
                tens.add((x, y))
        for x, y, w in digits:
            if (x, y) in tens:
                continue
            above = [d for d in digits if abs(d[0] - x) < 1 and 10 < y - d[1] < 13.5 and (d[0], d[1]) in tens]
            cells.append((y, x, int((above[0][2] if above else "") + w)))
        marks.sort()
        # A lone digit may sit between its row's two lines: rows are told apart by a gap.
        cells.sort()
        ordered, row = [], []
        for c in cells:
            if row and c[0] - row[0][0] > 15:
                ordered += sorted(row, key=lambda r: r[1])
                row = []
            row.append(c)
        ordered += sorted(row, key=lambda r: r[1])
        for y, x, v in ordered:
            before = [m for m in marks if m[0] < y - 14]
            owner = before[-1][1] if before else current
            if before and owner is None:
                continue
            if owner is not None:
                tables.setdefault(owner, []).append(v)
        named = [m[1] for m in marks if m[1] is not None]
        if named:
            current = named[-1]
    return tables


TABLES = scans()


def scan(n, size):
    s = TABLES[n]
    assert sorted(s) == list(range(size)), (n, s)
    return s


t = ""
for n, nm, size in SCANS:
    s = scan(n, size)
    assert s[0] == 0
    t += fmt(nm, "u8", s, f"Table {n}.")
write("scan.rs", "The zigzag scan tables (clause 11.9): where each coefficient in coded order goes.", t)
