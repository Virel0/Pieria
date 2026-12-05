"""Shared tools for the measuring scripts: writes crafted MP3 frames and has two independent
decoders, ffmpeg's (`-c:a mp3float`) and Apple's AudioToolbox (`-c:a mp3_at`), run as black
boxes through ffmpeg, decode them. Standard library only.

The frame layout written here is the one docs/observations/mp3-layout.md records, observed from
LAME's files and confirmed with crafted frames.
"""

import array
import os
import subprocess
import tempfile

FFMPEG = os.environ.get("FFMPEG", "ffmpeg")
DECODERS = ("mp3float", "mp3_at")

# (version bits, sample rate index) -> rate, as observed (mp3-layout.md).
RATES = {
    (3, 0): 44100, (3, 1): 48000, (3, 2): 32000,
    (2, 0): 22050, (2, 1): 24000, (2, 2): 16000,
    (0, 0): 11025, (0, 1): 12000, (0, 2): 8000,
}
VERSION_OF_RATE = {rate: key for key, rate in RATES.items()}
# Bit rates in kbit/s by index, as observed (mp3-layout.md).
BITRATES_1 = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320]
BITRATES_2 = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]


class Bits:
    """Bits written most significant first."""

    def __init__(self, bits=()):
        self.bits = list(bits)

    def put(self, value, width):
        assert width == 0 or 0 <= value < (1 << width), (value, width)
        for i in range(width - 1, -1, -1):
            self.bits.append((value >> i) & 1)
        return self

    def extend(self, bits):
        self.bits.extend(bits.bits if isinstance(bits, Bits) else bits)
        return self

    def __len__(self):
        return len(self.bits)

    def tobytes(self, fill=0):
        bits = self.bits + [fill] * (-len(self.bits) % 8)
        out = bytearray()
        for i in range(0, len(bits), 8):
            byte = 0
            for b in bits[i:i + 8]:
                byte = byte * 2 + b
            out.append(byte)
        return bytes(out)


def bitstring(text):
    """'0110' as a list of bits."""
    return [int(c) for c in text if c in "01"]


class Granule:
    """One granule of one channel: its side information and its main data bits (scale factors
    then Huffman data)."""

    def __init__(self, data=(), **fields):
        self.data = list(data)
        self.big_values = 0
        self.global_gain = 210
        self.scalefac_compress = 0
        self.block_type = 0  # 0: window switching off
        self.mixed = 0
        self.tables = (0, 0, 0)
        self.subblock_gain = (0, 0, 0)
        self.region0 = 0
        self.region1 = 0
        self.preflag = 0
        self.scalefac_scale = 0
        self.count1table = 0
        self.part2_3_length = None
        for key, value in fields.items():
            assert hasattr(self, key), key
            setattr(self, key, value)

    def side(self, bits, lsf):
        length = len(self.data) if self.part2_3_length is None else self.part2_3_length
        bits.put(length, 12).put(self.big_values, 9).put(self.global_gain, 8)
        bits.put(self.scalefac_compress, 9 if lsf else 4)
        if self.block_type:
            bits.put(1, 1).put(self.block_type, 2).put(self.mixed, 1)
            bits.put(self.tables[0], 5).put(self.tables[1], 5)
            for gain in self.subblock_gain:
                bits.put(gain, 3)
        else:
            bits.put(0, 1)
            for table in self.tables:
                bits.put(table, 5)
            bits.put(self.region0, 4).put(self.region1, 3)
        if not lsf:
            bits.put(self.preflag, 1)
        bits.put(self.scalefac_scale, 1).put(self.count1table, 1)


def silent():
    return Granule()


class Stream:
    """Crafted frames at one sample rate. Each frame's main data begins where the last frame's
    ended, or as far back as main_data_begin reaches."""

    def __init__(self, rate, channels=1, mode=None, bitrate_index=14, crc=False):
        self.rate = rate
        self.version, self.rate_index = VERSION_OF_RATE[rate]
        self.lsf = self.version != 3
        self.channels = channels
        self.mode = mode if mode is not None else (3 if channels == 1 else 0)
        self.bitrate_index = bitrate_index
        self.crc = crc
        self.granules = 1 if self.lsf else 2
        self.frames = []

    def samples_per_frame(self):
        return 576 * self.granules

    def frame_length(self):
        per = 144 if not self.lsf else 72
        rates = BITRATES_2 if self.lsf else BITRATES_1
        return per * rates[self.bitrate_index] * 1000 // self.rate

    def side_length(self):
        if not self.lsf:
            return 17 if self.channels == 1 else 32
        return 9 if self.channels == 1 else 17

    def add(self, granules, scfsi=None, mode_extension=0):
        """granules[gr][ch]: Granule objects. scfsi: 4 flags per channel (MPEG-1)."""
        side = Bits()
        main = Bits()
        if not self.lsf:
            flags = scfsi or [0] * (4 * self.channels)
            for flag in flags:
                side.put(flag, 1)
        for gr in range(self.granules):
            for ch in range(self.channels):
                granules[gr][ch].side(side, self.lsf)
                main.extend(granules[gr][ch].data)
        self.frames.append((mode_extension, side, main))

    def add_silence(self, count=1):
        for _ in range(count):
            self.add([[silent() for _ in range(self.channels)] for _ in range(self.granules)])

    def tobytes(self):
        room = self.frame_length() - 4 - (2 if self.crc else 0) - self.side_length()
        most_back = 255 if self.lsf else 511
        areas = bytearray()
        begins = []
        end = 0
        for index, (_, _, main) in enumerate(self.frames):
            area = index * room
            start = max(end, area - most_back)
            data = main.tobytes()
            if start + len(data) > area + room:
                raise ValueError("main data too large for frame %d" % index)
            begins.append(area - start)
            areas.extend(bytes(room))
            areas[start:start + len(data)] = data
            end = start + len(data)
        out = bytearray()
        for index, (mode_extension, side, _) in enumerate(self.frames):
            header = Bits()
            header.put(0x7FF, 11).put(self.version, 2).put(1, 2).put(0 if self.crc else 1, 1)
            header.put(self.bitrate_index, 4).put(self.rate_index, 2).put(0, 1).put(0, 1)
            header.put(self.mode, 2).put(mode_extension, 2).put(0, 1).put(1, 1).put(0, 2)
            info = Bits()
            if not self.lsf:
                info.put(begins[index], 9).put(0, 5 if self.channels == 1 else 3)
            else:
                info.put(begins[index], 8).put(0, 1 if self.channels == 1 else 2)
            info.extend(side)
            out += header.tobytes()
            if self.crc:
                out += b"\0\0"
            out += info.tobytes()
            out += areas[index * room:(index + 1) * room]
        return bytes(out)


def decode(data, decoder, channels):
    """Decodes an MP3 stream with one of the two decoders: a float array per channel."""
    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "probe.mp3")
        with open(path, "wb") as f:
            f.write(data)
        run = subprocess.run(
            [FFMPEG, "-v", "quiet", "-f", "mp3", "-c:a", decoder, "-i", path, "-f", "f32le",
             "-"], stdout=subprocess.PIPE, check=True)
    pcm = array.array("f")
    pcm.frombytes(run.stdout)
    return [pcm[c::channels] for c in range(channels)]


def decode_both(data, channels):
    return {name: decode(data, name, channels) for name in DECODERS}


# AudioToolbox's output runs this many samples ahead of ffmpeg's: it leaves out its decoder's
# delay. Found by aligning the two outputs of a crafted frame; every measurement then checks
# both decoders' outputs at this offset.
AT_AHEAD = 529
WINDOW = 2304


def run_probes(granules, rate=44100, channels=1, mode=None, extra=None, offset=0):
    """Decodes one probe per two frames: probe i is the first granule of frame 2i + 1 (a list of
    one Granule per channel), every other granule silent. Gives, per decoder, a list of probes,
    each a list per channel of the WINDOW samples from the start of the probe's frame.
    `extra(i)` may give the frame's (scfsi, mode_extension, second granule)."""
    stream = Stream(rate, channels, mode)
    per_frame = stream.samples_per_frame()
    stream.add_silence(1)
    for i, probe in enumerate(granules):
        scfsi, mode_extension, second = None, 0, None
        if extra is not None:
            scfsi, mode_extension, second = extra(i)
        if stream.granules == 1:
            # One granule a frame: the probe's frame, then (if given) the granule after it,
            # then silence, four frames in all.
            stream.add([probe], scfsi, mode_extension)
            if second is not None:
                stream.add([second], None, mode_extension)
            stream.add_silence(3 if second is None else 2)
        else:
            stream.add([probe, second or [silent() for _ in range(channels)]], scfsi,
                       mode_extension)
            stream.add_silence(1)
    stream.add_silence(4)
    out = {}
    spacing = per_frame * (2 if stream.granules == 2 else 4)
    for name in DECODERS:
        pcm = decode(stream.tobytes(), name, channels)
        shift = AT_AHEAD if name == "mp3_at" else 0
        probes = []
        for i in range(len(granules)):
            start = per_frame + i * spacing - shift + offset
            probes.append([pcm[c][start:start + WINDOW] for c in range(channels)])
        out[name] = probes
    return out


def distance(a, b):
    return max((abs(x - y) for x, y in zip(a, b)), default=0.0)


def peak(a):
    return max((abs(x) for x in a), default=0.0)


def solve(matrix, vector):
    """Solves a small square system by Gaussian elimination with partial pivoting."""
    n = len(vector)
    m = [list(row) + [vector[i]] for i, row in enumerate(matrix)]
    for col in range(n):
        pivot = max(range(col, n), key=lambda r: abs(m[r][col]))
        m[col], m[pivot] = m[pivot], m[col]
        if abs(m[col][col]) < 1e-300:
            raise ValueError("singular")
        for r in range(n):
            if r != col:
                f = m[r][col] / m[col][col]
                if f:
                    for c in range(col, n + 1):
                        m[r][c] -= f * m[col][c]
    return [m[i][n] / m[i][i] for i in range(n)]


def least_squares(basis, target):
    """Coefficients c minimising |sum c_i basis_i - target|, and the residual's peak."""
    gram = [[sum(x * y for x, y in zip(a, b)) for b in basis] for a in basis]
    rhs = [sum(x * y for x, y in zip(a, target)) for a in basis]
    c = solve(gram, rhs)
    residual = list(target)
    for ci, a in zip(c, basis):
        for j, x in enumerate(a):
            residual[j] -= ci * x
    return c, peak(residual)


def read_huffman():
    """The code books measure_huffman.py wrote to huffman.rs: {table: (codes, linbits)}, codes
    {(x, y): bits}; and the count1 books {select: {(v, w, x, y): bits}}."""
    import re
    here = os.path.dirname(os.path.abspath(__file__))
    text = open(os.path.join(here, "huffman.rs")).read()
    books = {}
    for name, body in re.findall(r"static (\w+): \[\(u32, u8, u8\); \d+\] = \[(.*?)\];", text,
                                 re.S):
        codes = {}
        for code, length, value in re.findall(r"\(0b([01]+), (\d+), 0x([0-9a-f]+)\)", body):
            bits = [int(c) for c in code.rjust(int(length), "0")][-int(length):]
            codes[int(value, 16)] = bits
        books[name] = codes
    pairs = {}
    table_rows = text.split("PAIR_TABLES", 1)[1].split("= [", 1)[1].split("];", 1)[0]
    for i, row in enumerate(table_rows.strip().splitlines()):
        m = re.search(r"Some\(\(&(\w+), (\d+)\)\)", row)
        if m:
            codes = books[m.group(1)]
            pairs[i] = ({(v >> 4, v & 15): bits for v, bits in codes.items()}, int(m.group(2)))
    quads = {}
    for select in (0, 1):
        codes = books["QUADS_%d" % select]
        quads[select] = {tuple((v >> (3 - i)) & 1 for i in range(4)): bits
                         for v, bits in codes.items()}
    return pairs, quads


HUFFMAN = None


def encode_pair(table, x, y):
    """Bits for the pair (x, y) in `table`: the code, then each value's linbits (if escaped)
    and sign (if not zero), as mp3-huffman.md records."""
    global HUFFMAN
    if HUFFMAN is None:
        HUFFMAN = read_huffman()
    codes, linbits = HUFFMAN[0][table]
    keys = [min(abs(v), 15) if linbits else abs(v) for v in (x, y)]
    bits = list(codes[tuple(keys)])
    for k, v in zip(keys, (x, y)):
        if linbits and k == 15:
            extra = abs(v) - 15
            bits += [(extra >> (linbits - 1 - i)) & 1 for i in range(linbits)]
        if v:
            bits.append(1 if v < 0 else 0)
    return bits


def encode_quad(select, values):
    global HUFFMAN
    if HUFFMAN is None:
        HUFFMAN = read_huffman()
    bits = list(HUFFMAN[1][select][tuple(1 if v else 0 for v in values)])
    for v in values:
        if v:
            bits.append(1 if v < 0 else 0)
    return bits


def encode_lines(values, table=15):
    """Big-values bits for a whole list of line values (an even count), all in one table."""
    bits = []
    for i in range(0, len(values), 2):
        bits += encode_pair(table, values[i], values[i + 1])
    return bits
