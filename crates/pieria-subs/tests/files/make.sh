#!/bin/sh
# Makes the Matroska and MP4 test files in this folder from its hand-written subtitle files,
# with ffmpeg run as a black box: eight seconds of a tiny generated picture, so the files start
# at zero as real videos do, the subtitle tracks, and in the Matroska file two stand-in font
# attachments (a line of text each, not real fonts) and a note. Run it from this folder; the files are committed, so this is only needed to change
# them. ffmpeg's version changes the bytes but not what the tests read.
set -eu

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
printf 'A stand-in for a TrueType font.\n' > "$work/Title Font.ttf"
printf 'A stand-in for an OpenType font.\n' > "$work/sign"
printf 'A made-up attachment.\n' > "$work/notes.txt"
quiet='-hide_banner -loglevel error -y -bitexact'
picture='testsrc2=size=32x24:rate=5:duration=8'
video='-c:v libx264 -preset ultrafast -crf 51'

# Video, then SubRip, ASS, SSA and WebVTT tracks, two fonts (one known by its type alone) and a note.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -i styled.srt -i script.ass -i old.ssa -i cues.vtt \
  -map 0 -map 1 -map 2 -map 3 -map 4 $video -c:s copy \
  -attach "$work/Title Font.ttf" -metadata:s:t:0 mimetype=application/x-truetype-font \
  -attach "$work/sign" -metadata:s:t:1 mimetype=font/otf \
  -attach "$work/notes.txt" -metadata:s:t:2 mimetype=text/plain \
  text-tracks.mkv

# Video and 3GPP timed text, from the SubRip file.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$picture" -i styled.srt $video -c:s mov_text timed-text.mp4

# A Blu-ray presentation graphics stream (PGS), built here segment by segment from the format's
# community description, since ffmpeg has no PGS encoder: six display sets on a 1920 × 1080
# frame. An epoch starts with two objects in two windows, the second forced and sent in three
# pieces; then a palette update alone, the first object cropped, a clear screen, an acquisition
# point with the first object replaced, and a new epoch showing nothing. `pgs.sup` holds it with
# each segment's `PG` header and times, as a `.sup` file does.
python3 -I - <<'PY'
import struct

def seg(kind, body, pts):
    return b'PG' + struct.pack('>IIBH', pts, 0, kind, len(body)) + body

def rle(width, rows):
    out = bytearray()
    for row in rows:
        i = 0
        while i < width:
            c = row[i]; n = 1
            while i + n < width and row[i + n] == c and n < 16383:
                n += 1
            if c == 0:
                out += bytes([0, n]) if n < 64 else bytes([0, 0x40 | (n >> 8), n & 0xFF])
            elif n < 3:
                out += bytes([c]) * n
            elif n < 64:
                out += bytes([0, 0x80 | n, c])
            else:
                out += bytes([0, 0xC0 | (n >> 8), n & 0xFF, c])
            i += n
        out += b'\0\0'
    return bytes(out)

def pcs(number, state, palette_update, objects):
    body = struct.pack('>HHBHBBBB', 1920, 1080, 0x10, number, state,
                       0x80 if palette_update else 0, 0, len(objects))
    for o in objects:
        flags = (0x80 if 'crop' in o else 0) | (0x40 if o.get('forced') else 0)
        body += struct.pack('>HBBHH', o['id'], o['window'], flags, o['x'], o['y'])
        if 'crop' in o:
            body += struct.pack('>HHHH', *o['crop'])
    return body

def wds(windows):
    return bytes([len(windows)]) + b''.join(struct.pack('>BHHHH', *w) for w in windows)

def pds(version, entries):
    return bytes([0, version]) + b''.join(bytes(e) for e in entries)

def ods(oid, version, width, rows, pieces=1):
    data = struct.pack('>HH', width, len(rows)) + rle(width, rows)
    cut = [round(len(data) * k / pieces) for k in range(pieces + 1)]
    out = []
    for k in range(pieces):
        flag = (0x80 if k == 0 else 0) | (0x40 if k == pieces - 1 else 0)
        head = struct.pack('>HBB', oid, version, flag)
        if k == 0:
            head += struct.pack('>I', len(data))[1:]
        out.append(head + data[cut[k]:cut[k + 1]])
    return out

def picture(width, height, seed):
    # Stripes and a solid block, so every kind of run appears.
    rows = []
    for y in range(height):
        row = []
        for x in range(width):
            if y < 2 or y >= height - 2:
                row.append(0)
            elif (x // 7 + y // 5 + seed) % 5 == 0:
                row.append(1 + (x * 3 + y + seed) % 6)
            elif x > width - 70:
                row.append(7)
            else:
                row.append(0 if (x + seed) % 11 < 3 else 2)
        rows.append(row)
    return rows

out = bytearray()
def display_set(ms, segments):
    for kind, body in segments:
        out.extend(seg(kind, body, ms * 90))
    out.extend(seg(0x80, b'', ms * 90))

palette = [(1, 235, 128, 128, 255), (2, 16, 128, 128, 255), (3, 81, 240, 90, 255),
           (4, 145, 54, 34, 200), (5, 41, 110, 240, 128), (6, 170, 165, 166, 64),
           (7, 120, 100, 200, 255)]
update = [(1, 200, 140, 100, 255), (2, 60, 128, 128, 180), (7, 30, 200, 60, 255)]
first, second, third = picture(200, 40, 0), picture(120, 30, 3), picture(90, 20, 1)
a = dict(id=0, window=0, x=100, y=900)
b = dict(id=1, window=1, x=1500, y=100, forced=True)
windows = wds([(0, 100, 900, 200, 40), (1, 1500, 100, 120, 30)])
display_set(1000, [(0x16, pcs(0, 0x80, False, [a, b])), (0x17, windows), (0x14, pds(0, palette))]
            + [(0x15, p) for p in ods(0, 0, 200, first)]
            + [(0x15, p) for p in ods(1, 0, 120, second, 3)])
display_set(2500, [(0x16, pcs(1, 0x00, True, [a, b])), (0x14, pds(1, update))])
display_set(3500, [(0x16, pcs(2, 0x00, False, [dict(a, crop=(20, 5, 120, 25))])), (0x17, windows)])
display_set(4500, [(0x16, pcs(3, 0x00, False, [])), (0x17, windows)])
display_set(6000, [(0x16, pcs(4, 0x40, False, [a])), (0x17, windows), (0x14, pds(2, palette))]
            + [(0x15, p) for p in ods(0, 1, 90, third)])
display_set(7000, [(0x16, pcs(5, 0x80, False, [])), (0x17, wds([]))])
with open("pgs.sup", "wb") as f:
    f.write(out)
PY

# DVB subtitles in transport streams, built segment by segment from ETSI EN 300 743 by
# `dvb.py`: `dvb.ts` uses what ffmpeg's decoder also decodes, `dvb-hd.ts` the rest.
python3 -I dvb.py

# DVB subtitles as ffmpeg's encoder writes them, from the PGS stream, in Matroska. PGS gives no
# ends, so each picture is ended at the next.
# shellcheck disable=SC2086
ffmpeg $quiet -fix_sub_duration -i pgs.sup -c:s dvbsub dvb.mkv

# DVD subtitles: a VobSub pair built by `vobsub.py` from the description of sub-pictures, copied
# into Matroska by ffmpeg, and ffmpeg's own encoder's from the PGS stream, in Matroska and MP4.
python3 -I vobsub.py "$work"
# shellcheck disable=SC2086
ffmpeg $quiet -i "$work/vobsub.idx" -c:s copy vobsub.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -fix_sub_duration -i pgs.sup -c:s dvdsub dvd.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -fix_sub_duration -i pgs.sup -c:s dvdsub dvd.mp4

# The PGS stream copied into Matroska by ffmpeg, and into a Blu-ray transport stream by
# `pgs_m2ts.py`, since ffmpeg's MPEG-TS muxer doesn't write PGS as Blu-ray does.
# shellcheck disable=SC2086
ffmpeg $quiet -i pgs.sup -c:s copy pgs.mkv
python3 -I pgs_m2ts.py
