"""Measures MPEG audio layers I and II from two black-box decoders, ffmpeg's (`mp1float`,
`mp2float`) and Apple's AudioToolbox (`mp1_at`, `mp2_at`), with crafted frames, and writes
layers.rs: each layer's frame lengths and bit rates, bit allocation layouts and which one a
stream uses, quantization classes, scale factors, the scale factor selection, and joint stereo's
bounds. docs/observations/mp2-layout.md records the method and the results. An entry is taken
only where both decoders agree. Standard library only; run from this folder:

    python3 measure_layers.py

It takes about half an hour on eight processes. LAYERS_LENGTHS names a file that keeps the
frame lengths between runs, LAYERS_PICKLE one that keeps the results, and LAYERS_FROM writes
the tables again from such a file; LAYERS_OUT writes them somewhere else, to compare.

Every probe is a frame alone between silent ones. Most are a single 1 bit among zeros: in the
allocation, it gives one subband one channel a nonzero allocation, read with zero scale factor
and sample codes, so the output is that subband held at one value; after an allocation, it
changes the scale factor or the sample whose code it falls in. Reading which subband sounds,
and the subband samples back through the synthesis filter bank Layer III's measurements gave
(model.py), maps every bit of the frame.
"""

import json
import os
import pickle
import struct
import sys
from multiprocessing import Pool

import lab_layers as lab
from lab_layers import SubbandReader, Steady, decoders, frame, header, run

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.environ.get("LAYERS_OUT", os.path.join(HERE, "layers.rs"))
MPEG1 = (32000, 44100, 48000)
LSF = (16000, 22050, 24000)
LOW = (8000, 11025, 12000)
PER = {1: 384, 2: 1152}
# Steady fits use a stretch in the middle of the frame, away from its edges.
MIDDLE = {1: (192, 448), 2: (448, 960)}


def note(*args):
    print(*args, file=sys.stderr, flush=True)


def silent(layer, rate, index, length, mode=3, mode_extension=0):
    return frame(layer, rate, index, length, [], mode, mode_extension)


# Delays -------------------------------------------------------------------------------------

def delay(layer, rate, index, length):
    """AudioToolbox's lead over ffmpeg, from probes whose output both give: the shift where
    their outputs agree, ffmpeg's clipped to AudioToolbox's 16-bit range."""
    probes = [frame(layer, rate, index, length, [0] * p + [1]) for p in (3, 7, 11)]
    data = silent(layer, rate, index, length) + b"".join(
        f + silent(layer, rate, index, length) * 3 for f in probes)
    ff, at = (lab.decode(data, d, 1)[0] for d in decoders(layer))
    best = None
    for shift in range(0, 1200):
        err = 0.0
        for i in range(PER[layer], len(at) - 2000, 3):
            a = min(1.0, max(-1.0, ff[i + shift]))
            err = max(err, abs(a - at[i]))
            if best is not None and err >= best[1]:
                break
        if best is None or err < best[1]:
            best = (shift, err)
    return best


# Frame lengths and bit rates -----------------------------------------------------------------

def decodes(layer, rate, index, length, padding, name, count=6):
    h = header(layer, rate, index, padding=padding).tobytes()
    pcm = lab.decode((h + bytes(length - 4)) * count, name, 1)[0]
    return len(pcm) == count * PER[layer]


def frame_length(args):
    """The length at which a run of frames decodes whole, searched from `start` to `stop`: the
    decoders take frames only at the length they work out from the header, so any other
    length loses frames. Gives it if both decoders agree."""
    layer, rate, index, padding, start, stop = args
    first, second = decoders(layer)
    for length in range(start, stop):
        if decodes(layer, rate, index, length, padding, first):
            other = decodes(layer, rate, index, length, padding, second)
            return args, (length if other else None)
    return args, None


def bit_rates(lengths):
    """Each layer and version's bit rate (kbit/s) by index, and the length formula, where one
    integer rate gives every sample rate's measured lengths: units of `unit` bytes,
    `per` · rate / sample rate of them rounded down, plus one for padding."""
    result = {}
    for layer in (1, 2):
        for family, rates in (("mpeg1", MPEG1), ("lsf", LSF)):
            for unit, per in ((4, 12), (1, 144), (1, 72)):
                table = [0]
                ok = True
                for index in range(1, 15):
                    seen = [(rate, lengths.get((layer, rate, index, 0)),
                             lengths.get((layer, rate, index, 1))) for rate in rates]
                    if any(a is None for _, a, _ in seen):
                        ok = False
                        break
                    rate0, length0, _ = seen[0]
                    kbps = round(length0 / unit * rate0 / per / 1000)
                    for rate, plain, padded in seen:
                        want = unit * (per * kbps * 1000 // rate)
                        if (plain, padded) != (want, want + unit):
                            ok = False
                    table.append(kbps)
                if ok:
                    result[(layer, family)] = (unit, per, table)
                    break
    return result


# Allocation layouts --------------------------------------------------------------------------

def layout(args):
    """The allocation fields of one stream kind, in stream order: (subband, channel, width),
    channel None for a field both channels share (joint stereo)."""
    layer, rate, index, length, channels = args[:5]
    mode = args[5] if len(args) > 5 else (3 if channels == 1 else 0)
    mode_extension = args[6] if len(args) > 6 else 0
    reach = min(300 if channels == 2 else 150, 8 * (length - 4))
    blank = silent(layer, rate, index, length, mode, mode_extension)
    probes = [frame(layer, rate, index, length, [0] * p + [1], mode, mode_extension)
              for p in range(reach)]
    steady = Steady(slots=lab.SLOTS[layer], part=MIDDLE[layer])
    out = run(probes, layer, channels, blank)
    hits = {}
    for name, segs in out.items():
        seen = []
        for seg in segs:
            heard = [(c, steady.which(s)) for c, s in enumerate(seg)]
            heard = [(c, w[0]) for c, w in heard if w is not None]
            if len(heard) == 2 and heard[0][1] == heard[1][1]:
                heard = [(None, heard[0][1])]
            seen.append(heard[0] if len(heard) == 1 else (None if not heard else "mixed"))
        hits[name] = seen
    first, second = (hits[n] for n in decoders(layer))
    if first != second:
        return args, None
    fields = []
    for p, hit in enumerate(first):
        if hit is None or hit == "mixed":
            continue
        channel, subband = hit
        if fields and fields[-1][0] == subband and fields[-1][1] == channel \
                and fields[-1][3] == p - 1:
            fields[-1][2] += 1
            fields[-1][3] = p
        else:
            fields.append([subband, channel, 1, p])
    # The allocation is one run of fields from the first bit; anything after silence isn't.
    end = 0
    for f in fields:
        if f[3] - f[2] + 1 != end:
            return args, None
        end = f[3] + 1
    if any(hit is not None for hit in first[end:]):
        return args, None
    return args, [(s, c, w) for s, c, w, _ in fields]


# Payload bits --------------------------------------------------------------------------------

def bits_of(value, width):
    return [(value >> (width - 1 - i)) & 1 for i in range(width)]


def allocation_bits(fields, choices):
    """The allocation bits of `fields` with `choices[(channel, subband)]`, else 0."""
    out = []
    for s, c, w in fields:
        out += bits_of(choices.get((c, s), 0), w)
    return out


READERS = {}


def reader(pairs):
    key = tuple(pairs)
    if key not in READERS:
        READERS[key] = SubbandReader(key, lab.SPAN)
    return READERS[key]


class Kind:
    """A stream kind: layer, rate, bit rate index, frame length, channels and joint stereo."""

    def __init__(self, layer, rate, index, length, channels=1, mode=None, mode_extension=0):
        self.layer, self.rate, self.index, self.length = layer, rate, index, length
        self.channels = channels
        self.mode = mode if mode is not None else (3 if channels == 1 else 0)
        self.mode_extension = mode_extension
        self.slots = lab.SLOTS[layer]

    def frame(self, bits):
        return frame(self.layer, self.rate, self.index, self.length, bits, self.mode,
                     self.mode_extension)

    def samples(self, frames_bits, pairs):
        """Each frame's subband samples at `pairs` ((channel, subband)), every slot, per
        decoder, and the fits' largest residual."""
        blank = self.frame([])
        probes = [self.frame(b) for b in frames_bits]
        out = run(probes, self.layer, self.channels, blank)
        own = {c: [(s, t) for ch, s in pairs if ch == c for t in range(self.slots)]
               for c in range(self.channels)}
        result, worst = {}, 0.0
        for name, segs in out.items():
            frames = []
            for seg in segs:
                values = {}
                for c, keys in own.items():
                    if not keys:
                        continue
                    v, residual = reader(keys).read(seg[c])
                    worst = max(worst, residual)
                    for (s, t), x in zip(keys, v):
                        values[(c, s, t)] = x
                frames.append(values)
            result[name] = frames
        return result, worst


def changes(base, other, floor):
    """The (channel, subband, slot) whose samples differ by more than `floor`, with their
    ratio to the base where it isn't zero."""
    out = {}
    for key, b in base.items():
        o = other[key]
        if abs(o - b) > floor:
            out[key] = (o / b) if abs(b) > 1e-12 else None
    return out


def bit_map(kind, prefix, length, pairs):
    """What flipping each of `length` bits after `prefix` (the rest zero) changes, per decoder:
    a list of change dicts (changes()). ffmpeg's float output shows every change;
    AudioToolbox's 16-bit output only those above its steps, so it's compared above them."""
    frames = [prefix + [0] * length]
    for q in range(length):
        bits = prefix + [0] * length
        bits[len(prefix) + q] = 1
        frames.append(bits)
    values, worst = kind.samples(frames, pairs)
    maps = {}
    for name, per in values.items():
        floor = 1e-5 if name.endswith("float") else 2e-3
        maps[name] = [changes(per[0], f, floor) for f in per[1:]]
    return maps, worst


# Reading the payload ------------------------------------------------------------------------

def granule_of(kind, slot):
    """Layer II's samples come three to a granule; Layer I's one."""
    return slot // 3 if kind.layer == 2 else slot


def structure(kind, prefix, length, pair):
    """The payload of one allocated (channel, subband) with zero scale factors and codes, from
    ffmpeg's bit map: the bits that change nothing first (the scale factor selection, whose
    choices can't show while every scale factor is the same), then each scale factor field
    (the bits that scale a run of slots), then each granule's code bits and the slots each bit
    reaches. Gives (selection bits, [(first bit, width, slots)], [(first bit, width, [slots
    per bit])])."""
    maps, _ = bit_map(kind, prefix, length, [pair])
    seen = maps[decoders(kind.layer)[0]]
    q = 0
    while q < len(seen) and not seen[q]:
        q += 1
    selection = q
    scales = []
    while q < len(seen) and seen[q] and all(r is not None and 0 < r < 1
                                            for r in seen[q].values()):
        slots = sorted(t for _, _, t in seen[q])
        if scales and scales[-1][2] == slots:
            scales[-1][1] += 1
        else:
            scales.append([q, 1, slots])
        q += 1
    codes = []
    while q < len(seen) and seen[q]:
        slots = sorted(t for _, _, t in seen[q])
        g = {granule_of(kind, t) for t in slots}
        if len(g) != 1:
            return None
        g = g.pop()
        if codes and codes[-1][3] == g:
            codes[-1][1] += 1
            codes[-1][2].append(slots)
        else:
            codes.append([q, 1, [slots], g])
        q += 1
    return selection, [tuple(s) for s in scales], [(c[0], c[1], c[2]) for c in codes]


def set_bits(bits, at, value, width):
    bits[at:at + width] = bits_of(value, width)


def code_values(kind, prefix, scales, code_at, width, codes, pair, scale_index):
    """The first granule's samples for each code in `codes`, written at `code_at` with the scale
    factors at `scale_index`, per decoder."""
    frames = []
    for code in codes:
        bits = prefix + [0] * (code_at + width + 8)
        for at, w, _ in scales:
            set_bits(bits, len(prefix) + at, scale_index, w)
        set_bits(bits, len(prefix) + code_at, code, width)
        frames.append(bits)
    values, worst = kind.samples(frames, [pair])
    per = 3 if kind.layer == 2 else 1
    c, s = pair
    return {name: [[f[(c, s, t)] for t in range(per)] for f in fs]
            for name, fs in values.items()}, worst


def class_of(kind, prefix, scales, granule0, pair):
    """A quantization class from its codes' values: whether its codes are grouped, the bits of
    a code, its levels, and each level's value at scale factor 9. The levels and values come
    from ffmpeg's output and are taken only where AudioToolbox's agrees on every valid code;
    codes past the last level are listed with each decoder's values, as the two differ there."""
    at, width, per_bit = granule0
    grouped = any(len(s) > 1 for s in per_bit)
    bits = width if grouped else sum(1 for s in per_bit if s == per_bit[0])
    count = 1 << bits
    codes = list(range(count)) if count <= 1024 else sorted(
        {0, 1, 2, 3, count // 2 - 2, count // 2 - 1, count // 2, count // 2 + 1, count - 2,
         count - 1})
    values, worst = code_values(kind, prefix, scales, at, bits, codes, pair, 9)
    rows, other = values.values()
    first = [r[0] for r in rows]
    if grouped:
        # Levels: the first code at which the second sample moves.
        levels = next(c for c in codes[1:] if abs(rows[c][1] - rows[0][1]) > 1e-6)
        valid = levels ** 3
        for c in range(min(valid, len(codes))):
            digits = (c % levels, c // levels % levels, c // levels // levels)
            want = [rows[d][0] for d in digits]
            if any(abs(x - y) > 1e-6 for x, y in zip(rows[c], want)):
                return None
        level_values = [rows[d][0] for d in range(levels)]
    else:
        # The middle level is zero: the code giving it is (levels - 1) / 2.
        middle = min(zip(codes, first), key=lambda cv: abs(cv[1]))[0]
        levels = 2 * middle + 1
        valid = levels
        slope = -first[0] / middle
        for c, v in zip(codes, first):
            if c < levels and abs(v - (first[0] + slope * c)) > 2e-6:
                return None
        level_values = [first[0] + slope * c for c in range(min(levels, 4))]
    for c, r, o in zip(codes, rows, other):
        if c < valid and any(abs(x - y) > 4e-5 for x, y in zip(r, o)):
            return None
    beyond = [(c, r, o) for c, r, o in zip(codes, rows, other) if c >= valid]
    return {"grouped": grouped, "bits": bits, "levels": levels, "values": level_values,
            "beyond": beyond, "worst": worst}


def label(kind, change_sets):
    """Names what each payload bit of a bit map changed: ("none",), ("scale", channel,
    subband, first slot) for a bit that scales a run of slots of one subband and channel, or
    ("code", granule, ((channel, subband, slots)...)) for one that changes samples of one
    granule."""
    out = []
    for ch in change_sets:
        if not ch:
            out.append(("none",))
            continue
        keys = sorted(ch)
        targets = sorted({(c, s) for c, s, _ in keys})
        granules = {granule_of(kind, t) for _, _, t in keys}
        if all(r is not None and 0 < r < 1 for r in ch.values()) and len(targets) == 1 \
                and len(keys) > 3:
            out.append(("scale", targets[0][0], targets[0][1], keys[0][2]))
        elif len(granules) == 1:
            reach = tuple((c, s, tuple(sorted(t for cc, ss, t in keys if (cc, ss) == (c, s))))
                          for c, s in targets)
            out.append(("code", granules.pop(), reach))
        else:
            out.append(("other", tuple(keys)))
    return out


def runs(labels):
    """Consecutive equal field names, with their first bit and width: a code's bits are one
    field while they change the same granule, channel and subband."""
    fields = []
    for q, lab_ in enumerate(labels):
        name = lab_[:4] if lab_[0] == "scale" else (
            ("code", lab_[1], tuple((c, s) for c, s, _ in lab_[2])) if lab_[0] == "code"
            else lab_)
        if fields and fields[-1][0] == name:
            fields[-1][2] += 1
        else:
            fields.append([name, q, 1])
    return [(n, q, w) for n, q, w in fields]


def payload_order(kind, fields, alloc, length, scale_index=None, selection=None):
    """The payload's fields in order for allocations `alloc`, from ffmpeg's bit map (and
    AudioToolbox's, which must agree where it shows): (name, first bit, width)."""
    prefix = allocation_bits(fields, alloc)
    pairs = sorted(alloc)
    maps, _ = bit_map(kind, prefix + (selection or []), length, pairs)
    first, second = (maps[n] for n in decoders(kind.layer))
    return runs(label(kind, first))


def selections(kind, fields, pair, bits_wide):
    """What each scale factor selection value does, for one allocated (channel, subband): the
    scale factor fields it reads and the slots each scales (a run of first slots)."""
    out = {}
    for value in range(1 << bits_wide):
        order = payload_order(kind, fields, {pair: 1}, 40,
                              selection=bits_of(value, bits_wide))
        out[value] = [f[0][3] for f in order if f[0][0] == "scale"]
    return out


def zero_code_values(kind, fields, scale_fields, choices, code_at):
    """The value each allocation in `choices` ((channel, subband, index)) gives with the scale
    factors at 9 and every code zero, per decoder, from one steady fit each."""
    frames = []
    for c, s, i in choices:
        bits = allocation_bits(fields, {(c, s): i}) + [0] * (code_at + 8)
        base = len(allocation_bits(fields, {}))
        for at, w in scale_fields:
            set_bits(bits, base + at, 9, w)
        frames.append(bits)
    blank = kind.frame([])
    out = run([kind.frame(b) for b in frames], kind.layer, kind.channels, blank)
    steady = Steady(slots=kind.slots, part=MIDDLE[kind.layer])
    values = {}
    for name, segs in out.items():
        values[name] = [steady.fit(seg[c], s) for seg, (c, s, _) in zip(segs, choices)]
    return values


def measure_scales(kind, fields, pair, scale_fields, code_at, code_bits, top_code):
    """Each scale factor index's value, from a code of the top level: ffmpeg's, with
    AudioToolbox's where its output isn't clipped."""
    frames = []
    for index in range(64):
        bits = allocation_bits(fields, {pair: 1}) + [0] * (code_at + code_bits + 8)
        base = len(allocation_bits(fields, {}))
        for at, w in scale_fields:
            set_bits(bits, base + at, index, w)
        set_bits(bits, base + code_at, top_code, code_bits)
        frames.append(bits)
    values, worst = kind.samples(frames, [pair])
    c, s = pair
    return {name: [f[(c, s, 0)] for f in fs] for name, fs in values.items()}, worst


# The whole measurement ------------------------------------------------------------------------

FAMILIES = (("mpeg1", MPEG1, 48000), ("lsf", LSF, 24000), ("low", LOW, 12000))


def sweep(args):
    """Every bit rate index's frame length at one sample rate, each searched from the last."""
    layer, rate = args
    out, start = {}, 5
    for index in range(1, 15):
        _, length = frame_length((layer, rate, index, 0, start, 2000))
        out[index] = length
        if length is None:
            break
        start = length + 1
    return args, out


def measure_lengths(pool):
    lengths = {}
    jobs = [(layer, middle) for layer in (1, 2) for _, _, middle in FAMILIES]
    for (layer, middle), found in pool.map(sweep, jobs):
        for index, length in found.items():
            lengths[(layer, middle, index, 0)] = length
    jobs = []
    for layer in (1, 2):
        for _, rates, middle in FAMILIES:
            for index in range(1, 15):
                known = lengths.get((layer, middle, index, 0))
                if known is None:
                    continue
                for rate in rates:
                    guess = known * middle // rate
                    for padding in (0, 1):
                        if (rate, padding) != (middle, 0):
                            jobs.append((layer, rate, index, padding, max(5, guess - 6),
                                         guess + 12))
    for (layer, rate, index, padding, _, _), length in pool.map(frame_length, jobs):
        lengths[(layer, rate, index, padding)] = length
    return lengths


def supported(lengths, layer):
    return sorted({(rate, index) for (lay, rate, index, pad), length in lengths.items()
                   if lay == layer and pad == 0 and length is not None})


def measure_layouts(pool, lengths, layer):
    jobs = [(layer, rate, index, lengths[(layer, rate, index, 0)], channels)
            for rate, index in supported(lengths, layer) for channels in (1, 2)]
    return {args[:5]: fields for args, fields in pool.map(layout, jobs)}


def first_kind(lengths, layer, layouts, fields_wanted, channels=1):
    """The stream kind with the longest frames that uses an allocation layout: a probe's codes
    must fit in its frame, or AudioToolbox refuses it and decodes nothing after."""
    found = [key for key, fields in layouts.items()
             if key[0] == layer and key[4] == channels and fields == fields_wanted]
    if not found:
        return None
    lay, rate, index, length, ch = max(found, key=lambda k: (k[3], k[1], k[2]))
    return Kind(layer, rate, index, length, channels), fields_wanted


def measure_layer(pool, lengths, layer):
    """Everything about one layer: (results, notes)."""
    layouts = measure_layouts(pool, lengths, layer)
    mono = {k: v for k, v in layouts.items() if k[4] == 1 and v is not None}
    distinct = []
    for fields in mono.values():
        if fields not in distinct:
            distinct.append(fields)
    # The reference: the first layout's subband 0 at index 1.
    kind, fields = first_kind(lengths, layer, layouts, distinct[0])
    prefix = allocation_bits(fields, {(0, 0): 1})
    selection, scales, codes = structure(kind, prefix, 60, (0, 0))
    scale_fields = [(at, w) for at, w, _ in scales]
    code_at = codes[0][0]
    reference = class_of(kind, prefix, scales, codes[0], (0, 0))
    unit = reference["values"][-1] * reference["levels"] / (reference["levels"] - 1)
    note("layer", layer, "reference class", {k: reference[k] for k in
                                               ("grouped", "bits", "levels")}, "unit", unit)
    classes = {}
    tables = []
    for layout_d in distinct:
        kind_d, _ = first_kind(lengths, layer, layouts, layout_d)
        choices = [(0, s, i) for s, _, w in layout_d for i in range(1, 1 << w)]
        values = zero_code_values(kind_d, layout_d, scale_fields, choices, code_at + 64)
        first, second = (values[n] for n in decoders(layer))
        levels = {}
        for (c, s, i), (v, _), (v2, _) in zip(choices, first, second):
            if abs(v) < 1e-9:
                levels[(s, i)] = 0
                continue
            if abs(v - v2) > 1e-4:
                note("disagree", layer, s, i, v, v2)
                levels[(s, i)] = None
                continue
            # 1/levels from the zero code's value; a class already read whose levels are
            # within the fit's noise of it is the one, else this one is read in full.
            inverse = 1 + v / unit
            known = [lv for lv in classes if abs(1 / lv - inverse) < 3e-6]
            if not known:
                prefix_d = allocation_bits(layout_d, {(0, s): i})
                st = structure(kind_d, prefix_d, code_at + 70, (0, s))
                found = class_of(kind_d, prefix_d, st[1], st[2][0], (0, s))
                if found is None or abs(1 / found["levels"] - inverse) >= 3e-6:
                    note("unread class", layer, s, i, v)
                    levels[(s, i)] = None
                    continue
                classes[found["levels"]] = found
                note("class", {k: found[k] for k in ("grouped", "bits", "levels")})
                known = [found["levels"]]
            levels[(s, i)] = known[0]
        tables.append([(w, [levels.get((s, i), 0) for i in range(1 << w)])
                       for s, _, w in layout_d])
    top = 2 if reference["grouped"] else reference["levels"] - 1
    scale_values, _ = measure_scales(kind, fields, (0, 0), scale_fields, code_at,
                                     reference["bits"], top)
    result = {"layouts": layouts, "distinct": distinct, "tables": tables, "classes": classes,
              "scales": scale_values, "selection_bits": selection,
              "reference_top": reference["values"][-1] / unit}
    if selection:
        result["selections"] = selections(kind, fields, (0, 0), selection)
    stereo_kind, stereo_fields = first_kind(lengths, layer, layouts,
                                            layouts[(layer, kind.rate, kind.index,
                                                     kind.length, 2)], 2)
    result["order"] = payload_order(stereo_kind, stereo_fields,
                                    {(0, 0): 1, (1, 0): 1, (0, 1): 1, (1, 1): 1}, 160)
    joint = {}
    for ext in range(4):
        args = (layer, kind.rate, kind.index, kind.length, 2, 1, ext)
        _, joint_fields = layout(args)
        joint[ext] = joint_fields
    result["joint"] = joint
    # Above the bound: one allocation, then each channel's scale factors, and one code.
    bound = bounds(result)[0]
    joint_kind = Kind(layer, kind.rate, kind.index, kind.length, 2, 1, 0)
    prefix = allocation_bits(joint[0], {(0, 0): 1, (1, 0): 1, (None, bound): 1})
    maps, _ = bit_map(joint_kind, prefix, 160, [(0, 0), (1, 0), (0, bound), (1, bound)])
    result["joint_order"] = runs(label(joint_kind, maps[decoders(layer)[0]]))
    return result


# Writing layers.rs ---------------------------------------------------------------------------

RATE_ORDER = (44100, 48000, 32000, 22050, 24000, 16000)


def widths(fields):
    """A layout's allocation width per subband (its first channel's fields)."""
    return [w for s, c, w in fields if c in (0, None)]


def scale_table(result):
    """The scale factors by index, from the reference class's top code: each measured value
    must land within 1e-6 of 2^(1 - i/3) times the code's level, as near as the fits read, and
    is written as that. (ffmpeg's own scale factors differ from it by up to about 1e-7 at the
    output, from its fixed-point arithmetic, differently for each class.)"""
    top = result["reference_top"]
    out = []
    ff = result["scales"][decoders(2)[0]] if "mp2float" in result["scales"] else None
    values = ff or list(result["scales"].values())[0]
    for i, v in enumerate(values):
        want = 2 ** (1 - i / 3)
        got = v / top
        if abs(v - want * top) > 1e-6:
            note("scale factor", i, "measured", got, "not", want)
            out.append(got)
        else:
            out.append(want)
    return out


def selection_table(result):
    """For each selection value, which of the scale factors read each third takes."""
    table = []
    for value in range(4):
        firsts = result["selections"][value]
        row = []
        for part in (0, 12, 24):
            row.append(max(j for j, f in enumerate(firsts) if f <= part))
        table.append(row)
    return table


def bounds(result):
    out = []
    for ext in range(4):
        fields = result["joint"][ext]
        shared = [s for s, c, w in fields if c is None]
        out.append(min(shared) if shared else 32)
    return out


def rust_float(v):
    """The shortest decimal that reads back as the same f32."""
    single = struct.unpack("f", struct.pack("f", v))[0]
    for digits in range(1, 10):
        text = "%.*g" % (digits, single)
        if struct.unpack("f", struct.pack("f", float(text)))[0] == single:
            if "e" in text:
                mantissa, exponent = text.split("e")
                if "." not in mantissa:
                    mantissa += ".0"
                return "%se%d" % (mantissa, int(exponent))
            return text if "." in text else text + ".0"
    return repr(single)


def write(rates, results):
    l1, l2 = results[1], results[2]
    classes = sorted({(c["levels"], c["bits"], c["grouped"])
                      for r in (l1, l2) for c in r["classes"].values() if c})
    # A layout's levels name its layer's class: Layer I's three levels aren't grouped,
    # Layer II's are.
    class_id = {(layer, lv): classes.index((c["levels"], c["bits"], c["grouped"])) + 1
                for layer, r in ((1, l1), (2, l2)) for lv, c in r["classes"].items() if c}
    lines = ['//! MPEG audio layers I and II, measured from two black-box decoders by',
             '//! `measure_layers.py`, which wrote this file (`docs/observations/mp2-layout.md`).',
             '', '/// A subband\'s allocation field: its width in bits, and the class (in `CLASSES`) each',
             '/// value names, 0 for none.', 'pub(crate) type Band = (u8, [u8; 16]);', '']
    for layer, name in ((1, "LAYER1_BITRATES"), (2, "LAYER2_BITRATES")):
        rows = [rates[(layer, fam)][2] for fam in ("mpeg1", "lsf")]
        lines.append("/// Layer %s's bit rates in kbit/s by index: MPEG-1, then MPEG-2's rates." %
                     ("I" if layer == 1 else "II"))
        lines.append("pub(crate) static %s: [[u16; 15]; 2] = [" % name)
        lines += ["    [%s]," % ", ".join(str(x) for x in r) for r in rows]
        lines += ["];", ""]

    def band_rows(table, layer):
        out = []
        for w, levels in table:
            ids = [class_id.get((layer, lv), 0) for lv in levels] + [0] * (16 - len(levels))
            out.append("    (%d, [%s])," % (w, ", ".join(str(x) for x in ids)))
        return out
    lines += ["/// Layer I's allocation: every subband's.", "#[rustfmt::skip]",
              "pub(crate) static LAYER1_LAYOUT: [Band; %d] = [" % len(l1["tables"][0])]
    lines += band_rows(l1["tables"][0], 1) + ["];", ""]
    names = []
    for n, table in enumerate(l2["tables"]):
        names.append("LAYOUT_%d" % n)
        lines += ["/// Layer II allocation layout %d." % n, "#[rustfmt::skip]",
                  "static LAYOUT_%d: [Band; %d] = [" % (n, len(table))]
        lines += band_rows(table, 2) + ["];", ""]
    lines += ["/// Layer II's allocation layouts.",
              "pub(crate) static LAYER2_LAYOUTS: [&[Band]; %d] = [%s];" % (
                  len(names), ", ".join("&" + x for x in names)), ""]
    distinct_widths = [widths(d) for d in l2["distinct"]]
    lines += ["/// Which layout a Layer II stream uses, by mono or not, then sample rate (44.1, 48",
              "/// and 32 kHz, then 22.05, 24 and 16), then bit rate index; 255 for none measured.",
              "#[rustfmt::skip]",
              "pub(crate) static LAYER2_LAYOUT_OF: [[[u8; 15]; 6]; 2] = ["]
    for channels in (1, 2):
        lines.append("    [")
        for rate in RATE_ORDER:
            row = [255]
            for index in range(1, 15):
                found = [v for k, v in l2["layouts"].items()
                         if k[1] == rate and k[2] == index and k[4] == channels and v]
                row.append(distinct_widths.index(widths(found[0]))
                           if found and widths(found[0]) in distinct_widths else 255)
            lines.append("        [%s]," % ", ".join(str(x) for x in row))
        lines.append("    ],")
    lines += ["];", ""]
    lines += ["/// Quantization classes, from 1: levels, bits a code takes, and whether one code",
              "/// holds three samples' levels as digits, lowest first.",
              "pub(crate) static CLASSES: [(u32, u8, bool); %d] = [" % (len(classes) + 1),
              "    (1, 0, false),"]
    lines += ["    (%d, %d, %s)," % (lv, b, "true" if g else "false") for lv, b, g in classes]
    lines += ["];", ""]
    scales = scale_table(l2)
    lines += ["/// Scale factors by index, 2^(1 - i/3), as measured.", "#[rustfmt::skip]",
              "pub(crate) static SCALES: [f32; 64] = ["]
    for i in range(0, 64, 4):
        lines.append("    %s," % ", ".join(rust_float(v) for v in scales[i:i + 4]))
    lines += ["];", ""]
    lines += ["/// Layer II's scale factor selection: for each value, which of the scale factors",
              "/// read each third of the frame takes.",
              "pub(crate) static SELECTION: [[u8; 3]; 4] = [%s];" % ", ".join(
                  "[%s]" % ", ".join(str(x) for x in row) for row in selection_table(l2)), ""]
    lines += ["/// Joint stereo's first shared subband by mode extension: Layer I's, then II's.",
              "pub(crate) static BOUNDS: [[u8; 4]; 2] = [[%s], [%s]];" % (
                  ", ".join(str(x) for x in bounds(l1)), ", ".join(str(x) for x in bounds(l2))),
              ""]
    # The tables keep the layout written here, rustfmt or not.
    out = []
    for line in lines:
        if line.startswith(("pub(crate) static", "static")) and (not out or
                                                                 out[-1] != "#[rustfmt::skip]"):
            out.append("#[rustfmt::skip]")
        out.append(line)
    with open(OUT, "w") as f:
        f.write("\n".join(out))


def set_delays(delays):
    lab.AT_DELAY.update(delays)


def main():
    saved = os.environ.get("LAYERS_FROM")
    if saved:
        # Writes layers.rs again from a run's results (LAYERS_PICKLE), without measuring.
        with open(saved, "rb") as f:
            write(*pickle.load(f))
        return
    with Pool(8) as pool:
        # A cache of the lengths, to measure the rest again without them (LAYERS_LENGTHS).
        cache = os.environ.get("LAYERS_LENGTHS")
        if cache and os.path.exists(cache):
            lengths = {tuple(int(x) for x in k.split()): v
                       for k, v in json.load(open(cache)).items()}
        else:
            lengths = measure_lengths(pool)
            if cache:
                    json.dump({"%d %d %d %d" % k: v for k, v in lengths.items()}, open(cache, "w"))
    for layer in (1, 2):
        rate, index = 48000, 8
        shift, err = delay(layer, rate, index, lengths[(layer, rate, index, 0)])
        lab.AT_DELAY[layer] = shift
        note("delay", layer, shift, err)
    rates = bit_rates(lengths)
    note("bit rates", rates)
    # A new pool, whose workers start with the delays just measured.
    with Pool(8, initializer=set_delays, initargs=(dict(lab.AT_DELAY),)) as pool:
        results = {layer: measure_layer(pool, lengths, layer) for layer in (1, 2)}
    with open(os.environ.get("LAYERS_PICKLE", os.devnull), "wb") as f:
        pickle.dump((rates, results), f)
    write(rates, results)
    with open(os.environ.get("LAYERS_DUMP", os.devnull), "w") as f:
        json.dump({"lengths": {"%d %d %d %d" % k: v for k, v in lengths.items()},
                   "rates": {"%d %s" % k: v for k, v in rates.items()},
                   "results": {str(layer): {k: (v if k != "layouts" else
                                               {"%d %d %d %d %d" % kk: vv
                                                for kk, vv in v.items()})
                                            for k, v in r.items() if k != "classes"}
                               for layer, r in results.items()},
                   "classes": {str(layer): {str(k): v for k, v in r["classes"].items()}
                               for layer, r in results.items()}},
                  f, indent=1, default=str)


if __name__ == "__main__":
    main()
