#!/bin/sh
# Makes the tagged music files the tag tests read, with ffmpeg run as a black box (and Python for
# an ID3v2.3 tag as other taggers write it), a fifth of a second of a tone each; then what
# ffprobe reads of their tags, and of what Melete's music conversion makes of them with ffmpeg
# (`-map 0:a:0 -map_metadata 0 -vn`). Then the VC-1 files the VC-1 tests read: ffmpeg has no
# VC-1 encoder, so Python writes VC-1 headers (SMPTE ST 421:2013) with filler frames, and
# ffmpeg copies them into Matroska and transport streams. Run it from this folder; the files
# are committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y'
tone='sine=f=440:d=0.2:r=8000'

# Tags as ffmpeg names them, ReplayGain's beside.
set -- -metadata "title=Tone Title" -metadata "artist=Some Artist" -metadata "album=An Album" \
  -metadata "album_artist=Album Artist" -metadata "track=3/12" -metadata "disc=1/2" \
  -metadata "date=2024-05-01" -metadata "genre=Ambient" -metadata "composer=A Composer" \
  -metadata "comment=A comment" -metadata "REPLAYGAIN_TRACK_GAIN=-6.50 dB" \
  -metadata "REPLAYGAIN_TRACK_PEAK=0.988000"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a flac "$@" tags.flac
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a libmp3lame "$@" tags.mp3
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a aac "$@" tags.m4a
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone" -c:a libopus "$@" tags.opus

# Vorbis comments as taggers write them: a name given twice, totals apart, and fields that
# aren't tags (an encoder and a channel mask).
python3 - <<'PY'
import struct
def block(fields):
    vendor = b"tagger"
    out = struct.pack("<I", len(vendor)) + vendor + struct.pack("<I", len(fields))
    for f in fields:
        out += struct.pack("<I", len(f.encode())) + f.encode()
    return out
data = open("tags.flac", "rb").read()
at, blocks = 4, []
while True:
    head = data[at]
    size = int.from_bytes(data[at + 1:at + 4], "big")
    blocks.append((head & 0x7F, data[at + 4:at + 4 + size]))
    at += 4 + size
    if head & 0x80:
        break
fields = ["TITLE=Tone Title", "ARTIST=Some Artist", "ARTIST=Second Artist",
          "ALBUMARTIST=Album Artist", "TRACKNUMBER=3", "TRACKTOTAL=12", "DISCNUMBER=1",
          "DATE=2024", "GENRE=Ambient", "DESCRIPTION=A comment", "COMPILATION=1",
          "REPLAYGAIN_TRACK_GAIN=-6.50 dB", "ENCODER=Some encoder",
          "WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x4"]
kept = [(0, blocks[0][1]), (4, block(fields))]
out = b"fLaC"
for i, (kind, body) in enumerate(kept):
    out += bytes([kind | (0x80 if i == len(kept) - 1 else 0)]) + len(body).to_bytes(3, "big") + body
open("tags-taggers.flac", "wb").write(out + data[at:])

# ID3v2.3 as taggers write it: Latin-1 and UTF-16 text, the year and day apart, a genre by
# its ID3v1 number, a comment, a compilation flag and ReplayGain in TXXX frames.
def frame(fid, body):
    return fid + struct.pack(">I", len(body)) + b"\0\0" + body
latin = lambda s: b"\0" + s.encode("latin-1")
utf16 = lambda s: b"\1\xff\xfe" + s.encode("utf-16-le")
frames = b"".join([
    frame(b"TIT2", utf16("Tone Title")), frame(b"TPE1", latin("Some Artist")),
    frame(b"TALB", latin("An Album")), frame(b"TPE2", latin("Album Artist")),
    frame(b"TRCK", latin("3/12")), frame(b"TPOS", latin("1/2")),
    frame(b"TYER", latin("2024")), frame(b"TDAT", latin("0305")),
    frame(b"TCON", latin("(26)")), frame(b"COMM", b"\0eng\0A comment"),
    frame(b"TCMP", latin("1")), frame(b"TSSE", latin("Some encoder")),
    frame(b"TXXX", b"\0REPLAYGAIN_TRACK_GAIN\0-6.50 dB"),
])
def syncsafe(n):
    return bytes([(n >> 21) & 0x7F, (n >> 14) & 0x7F, (n >> 7) & 0x7F, n & 0x7F])
mp3 = open("tags.mp3", "rb").read()
skip = 10 + sum((b & 0x7F) << s for b, s in zip(mp3[6:10], (21, 14, 7, 0)))
open("tags-v23.mp3", "wb").write(b"ID3\3\0\0" + syncsafe(len(frames)) + frames + mp3[skip:])
PY

# What ffprobe reads of each file's tags (the format's, and the stream's for Ogg), one
# `NAME=value` a line after the file's name; then of each converted as Melete converts music.
tags() {
  ffprobe -v error -show_entries format_tags:stream_tags -of flat "$1" |
    sed -E -n 's/^(format|streams\.stream\.0)\.tags\.([^=]*)="(.*)"$/\2=\3/p'
}
for source in tags.flac tags-taggers.flac tags.mp3 tags-v23.mp3 tags.m4a tags.opus; do
  echo "$source"
  tags "$source"
  for target in flac:flac alac:ipod aac:ipod mp3:mp3 opus:ogg; do
    codec=${target%:*} container=${target#*:}
    [ "$codec" = mp3 ] && codec=libmp3lame
    [ "$codec" = opus ] && codec=libopus
    out=$(mktemp)
    # shellcheck disable=SC2086
    ffmpeg $quiet -i "$source" -map 0:a:0 -map_metadata 0 -vn -c:a "$codec" -f "$container" "$out"
    echo "$source -> ${target%:*}"
    tags "$out"
    rm -f "$out"
  done
done > tags-ffprobe.txt

# VC-1: an Advanced profile byte stream (annex E) of two entry points, each before an I-frame
# and four P-frames, and a Main profile stream serialized as annex L lays it out. The frames
# are a picture type and filler, enough for ffmpeg to copy them, not to decode them.
python3 - <<'PY'
import struct

def pack(fields):
    bits = "".join(format(v, "0%db" % n) for v, n in fields)
    bits += "0" * (-len(bits) % 8)
    return bytes(int(bits[i:i + 8], 2) for i in range(0, len(bits), 8))

def escaped(payload):
    out, zeros = bytearray(), 0
    for b in payload:
        if zeros >= 2 and b <= 3:
            out.append(3)
            zeros = 0
        zeros = zeros + 1 if b == 0 else 0
        out.append(b)
    return bytes(out)

def unit(suffix, fields):
    return b"\0\0\1" + bytes([suffix]) + escaped(pack(fields + [(1, 1)]))

# Advanced, level 1, 4:2:0, 176x144 at most, progressive; a display extension of 176x144,
# 12:11 pixels, 25 frames a second, BT.709 primaries and transfer, BT.601 matrix.
sequence = unit(0x0F, [(3, 2), (1, 3), (1, 2), (0, 3), (31, 5), (0, 1), (87, 12), (71, 12),
                       (0, 1), (0, 1), (0, 1), (0, 1), (1, 1), (0, 1), (1, 1), (175, 14),
                       (143, 14), (1, 1), (2, 4), (1, 1), (0, 1), (2, 8), (1, 4), (1, 1),
                       (1, 8), (1, 8), (6, 8), (0, 1)])
# A closed entry point with the loop filter on and no coded size of its own.
entry = unit(0x0E, [(0, 1), (1, 1), (0, 1), (0, 1), (1, 1), (1, 1), (0, 1), (0, 2), (0, 1),
                    (0, 1), (0, 2), (0, 1), (0, 1), (0, 1)])
# Frames whose picture headers start with PTYPE, 110 for I and 0 for P, then filler.
i_frame = unit(0x0D, [(0b110, 3), (0x5A5A5A, 24)])
p_frame = unit(0x0D, [(0, 1), (0x5A5A5A, 24)])
stream = b""
for gop in range(2):
    stream += (sequence if gop == 0 else b"") + entry + i_frame + p_frame * 4
open("vc1-advanced.vc1", "wb").write(stream)
# The same coded at 176x144 for a display of 320x240 with square pixels, in BT.470 BG's
# primaries, a gamma of 2.2 and BT.601's matrix: three codes that differ.
shown = unit(0x0F, [(3, 2), (1, 3), (1, 2), (0, 3), (31, 5), (0, 1), (87, 12), (71, 12),
                    (0, 1), (0, 1), (0, 1), (0, 1), (1, 1), (0, 1), (1, 1), (319, 14),
                    (239, 14), (1, 1), (1, 4), (1, 1), (0, 1), (2, 8), (1, 4), (1, 1),
                    (5, 8), (4, 8), (6, 8), (0, 1)])
open("vc1-display.vc1", "wb").write(shown + entry + i_frame + p_frame * 4)

# The Main profile at 176x144 without B-frames, 25 frames a second: the sequence layer, then
# each frame's KEY flag and size, time in ms and data (FRMCNT, then PTYPE: 0 I, 1 P).
struct_c = pack([(4, 4), (0, 3), (31, 5), (1, 1), (0, 1), (0, 1), (1, 1), (1, 1), (0, 1),
                 (0, 2), (1, 1), (0, 1), (0, 1), (0, 1), (0, 1), (0, 3), (0, 2), (0, 1), (1, 1)])
frames = 10
rcv = struct.pack("<I", 0xC5000000 | frames) + struct.pack("<I", 4) + struct_c
rcv += struct.pack("<III", 144, 176, 12)
rcv += struct.pack("<III", (2 << 29) | 1000, 2_000_000, 25)
for n in range(frames):
    key = n % 5 == 0
    data = pack([(n % 4, 2), (0 if key else 1, 1), (0x5A5A5A, 24)])
    rcv += struct.pack("<II", (0x80000000 if key else 0) | len(data), n * 40) + data
open("vc1-main.rcv", "wb").write(rcv)
PY
# shellcheck disable=SC2086
ffmpeg $quiet -f vc1 -framerate 25 -i vc1-advanced.vc1 -c copy vc1-advanced.ts
# shellcheck disable=SC2086
ffmpeg $quiet -f vc1 -framerate 25 -i vc1-advanced.vc1 -c copy -mpegts_m2ts_mode 1 \
  vc1-advanced.m2ts
# shellcheck disable=SC2086
ffmpeg $quiet -f vc1 -framerate 25 -i vc1-advanced.vc1 -c copy vc1-advanced.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f vc1test -i vc1-main.rcv -c copy vc1-main.mkv
# shellcheck disable=SC2086
ffmpeg $quiet -f vc1 -framerate 25 -i vc1-display.vc1 -c copy vc1-display.ts
# AC-3 at 44.1 kHz and 56 kbit/s, mono: from its second frame on, each frame's fifth byte is
# 0x47, what Blu-ray's transport streams have there.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "sine=frequency=440:duration=0.1:sample_rate=44100" -ac 1 -c:a ac3 \
  -b:a 56k ac3-44k-56.ac3

# Parameter sets in the stream only: H.264 with its sequence and picture parameter sets before
# every keyframe, and AV1 with its sequence header in every key frame, each in an MP4 file whose
# configuration record is then emptied by hand (H.264's `avcC` of no parameter sets, AV1's
# `av1C` of no configuration OBUs), as some writers leave them. Then what ffprobe gives of each
# video stream: `width,height,extradata_size`.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=96x64:r=10:d=1 -c:v libx264 -preset veryfast -crf 45 -g 5 \
  -x264-params repeat-headers=1 -bsf:v h264_metadata -f h264 - |
  ffmpeg $quiet -f h264 -framerate 10 -i - -c copy h264-in-stream.mp4
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=s=96x64:r=10:d=1 -c:v libsvtav1 -preset 12 -crf 60 -g 5 \
  -pix_fmt yuv420p av1-in-stream.mp4
python3 - <<'PY'
import struct

def resize(data, path, at, end, delta):
    """Grows or shrinks every atom on `path`, the atoms holding the one being changed."""
    while at < end:
        size = int.from_bytes(data[at:at + 4], "big")
        kind = bytes(data[at + 4:at + 8])
        if kind == path[0]:
            struct.pack_into(">I", data, at, size + delta)
            if len(path) > 1:
                skip = {b"stsd": 16, b"avc1": 86, b"av01": 86}.get(kind, 8)
                resize(data, path[1:], at + skip, at + size, delta)
            return
        at += size

for name, entry, record, keep in [("h264-in-stream.mp4", b"avc1", b"avcC", 5),
                                  ("av1-in-stream.mp4", b"av01", b"av1C", 4)]:
    data = bytearray(open(name, "rb").read())
    at = data.find(record) - 4
    size = int.from_bytes(data[at:at + 4], "big")
    body = data[at + 8:at + size]
    # H.264: the record's first five bytes, then no SPS (0xE0) and no PPS; AV1: its four.
    new = bytes(body[:keep]) + (b"\xe0\x00" if record == b"avcC" else b"")
    delta = len(new) - len(body)
    path = [b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stsd", entry, record]
    moov = data.find(b"moov") - 4
    assert moov > data.find(b"mdat"), "the movie atom must follow the media"
    resize(data, path, 0, len(data), delta)
    data[at + 8:at + size] = new
    open(name, "wb").write(data)
PY
for name in h264-in-stream.mp4 av1-in-stream.mp4; do
  echo "$name"
  ffprobe -v error -select_streams v:0 -show_entries stream=width,height,extradata_size \
    -of csv=p=0 "$name"
done > in-stream-ffprobe.txt
