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

# An audiobook's tags in each container `pieria probe` reads tags from, a tenth of a second of a
# tone each, and what ffprobe reads of them: the file's tags, and an Ogg file's first stream's,
# one `NAME=value` a line after the file's name.
set -- -metadata "title=Book Title" -metadata "album=Book Album" \
  -metadata "artist=Book Author" -metadata "album_artist=Book Artist" \
  -metadata "composer=Book Composer" -metadata "narrator=Book Narrator" \
  -metadata "genre=Audiobook" -metadata "date=2025" -metadata "comment=Chapter one" \
  -metadata "description=About the book" -metadata "track=1/9" -metadata "disc=1/1" \
  -metadata "publisher=A Publisher" -metadata "copyright=2025 Someone" \
  -metadata "grouping=Series" -metadata "show=A Show" -metadata "network=A Network" \
  -metadata "media_type=2" -metadata "season_number=1" -metadata "episode_sort=3"
book='sine=f=440:d=0.1:r=8000'
for target in flac:flac mp3:libmp3lame m4a:aac opus:libopus mka:flac webm:libopus; do
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$book" -c:a "${target#*:}" "$@" "book.${target%:*}"
done
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$book" -ac 2 -c:a vorbis -strict -2 "$@" book.ogg

# Matroska tags as other muxers write them: the segment's title, then tags at several target
# levels, a name given twice, names ffmpeg renames, tags nested and in a language, and a track's
# tag, which isn't the file's. ffmpeg's own tags are dropped, and with them the seek head and
# cues, which would point past the inserted tags.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$book" -c:a flac -map_metadata -1 -metadata "title=Segment Title" \
  book-plain.mka
python3 - <<'PY'
def vint(data, at):
    n = 1
    while not data[at] & (0x80 >> (n - 1)):
        n += 1
    return int.from_bytes(data[at:at + n], "big") & ((1 << (7 * n)) - 1), n

def element_id(data, at):
    n = 1
    while not data[at] & (0x80 >> (n - 1)):
        n += 1
    return int.from_bytes(data[at:at + n], "big"), n

def element(eid, body):
    head = eid.to_bytes((eid.bit_length() + 7) // 8, "big")
    return head + (0x0100000000000000 | len(body)).to_bytes(8, "big") + body

def simple(name, value, language="und", children=()):
    body = element(0x45A3, name.encode()) + element(0x447A, language.encode())
    body += element(0x4487, value.encode())
    return element(0x67C8, body + b"".join(children))

def tag(level, simples, track=None):
    targets = element(0x68CA, bytes([level]))
    if track is not None:
        targets += element(0x63C5, track.to_bytes(4, "big"))
    return element(0x7373, element(0x63C0, targets) + b"".join(simples))

tags = element(0x1254C367, b"".join([
    tag(50, [simple("ARTIST", "First Author"), simple("TITLE", "Album Title"),
             simple("ARTIST", "Book Author"), simple("NARRATOR", "Book Narrator"),
             simple("SUMMARY", "Résumé", "fre"),
             simple("ALBUM", "Book Album", children=[simple("SORT_WITH", "Album, Book")])]),
    tag(30, [simple("PART_NUMBER", "4"), simple("LEAD_PERFORMER", "A Reader"),
             simple("ENCODER", "Some muxer")]),
    tag(30, [simple("LANGUAGE", "eng")], track=1),
]))
data = open("book-plain.mka", "rb").read()
_, n = element_id(data, 0)
size, m = vint(data, n)
at = n + m + size
head = data[:at]
_, n = element_id(data, at)
_, m = vint(data, at + n)
at += n + m
body, placed = b"", False
while at < len(data):
    eid, n = element_id(data, at)
    size, m = vint(data, at + n)
    raw = data[at:at + n + m + size]
    at += n + m + size
    # Seek head, cues, void and tags out.
    if eid in (0x114D9B74, 0x1C53BB6B, 0xEC, 0x1254C367):
        continue
    if eid == 0x1F43B675 and not placed:
        body, placed = body + tags, True
    body += raw
open("book-tags.mka", "wb").write(head + element(0x18538067, body))
PY
rm book-plain.mka

for name in book.flac book.mp3 book.m4a book.opus book.ogg book.mka book.webm book-tags.mka; do
  echo "$name"
  case $name in
    *.opus | *.ogg) entries=stream_tags ;;
    *) entries=format_tags ;;
  esac
  # Not `-of flat`, which writes `-` and `/` in names as `_`.
  ffprobe -v error -show_entries "$entries" -of default=noprint_wrappers=1 "$name" |
    sed -E -n 's/^TAG:([^=]*)=(.*)$/\1=\2/p'
done > book-ffprobe.txt
# Chapters in music files' tags, two seconds of a tone each: ID3v2.4 `CHAP` frames from
# ffmpeg's MP3 writer and ID3v2.3 ones as other taggers write them; `CHAPTERxxx` comments in
# FLAC and Ogg Vorbis (names in either case, one chapter without a title); and Nero's `chpl`
# list, written by hand into M4A files in both versions
# observed. Then what ffprobe reads of their chapters, and of a Matroska file's, one
# `start,end,title` a line after the file's name.
chapters=$(mktemp)
cat > "$chapters" <<'META'
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=800
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=800
END=1500
title=Second part
[CHAPTER]
TIMEBASE=1/1000
START=1500
END=2000
title=Lëtzte
META
tone2='sine=f=440:d=2:r=8000'
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone2" -i "$chapters" -map 0 -map_chapters 1 -c:a libmp3lame \
  chapters.mp3
rm -f "$chapters"
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone2" -c:a flac -metadata CHAPTER000=00:00:00.000 \
  -metadata CHAPTER000NAME=Opening -metadata CHAPTER001=00:00:00.800 \
  -metadata "CHAPTER001NAME=Second part" -metadata CHAPTER002=00:00:01.500 \
  -metadata CHAPTER002NAME=Lëtzte chapters.flac
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone2" -ac 2 -c:a vorbis -strict -2 \
  -metadata chapter001=00:00:00.000 -metadata chapter001name=Opening \
  -metadata CHAPTER002=00:00:00.800 -metadata CHAPTER010=00:00:01.500 \
  -metadata CHAPTER010NAME=Lëtzte chapters.ogg
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone2" -c:a aac chapters-plain.m4a
python3 - <<'PY'
import struct

# ID3v2.3 from the ID3v2.4 tag: the same CHAP frames with plain sizes, the last one's title
# left out.
def syncsafe(n):
    return bytes([(n >> 21) & 0x7F, (n >> 14) & 0x7F, (n >> 7) & 0x7F, n & 0x7F])
def frame(fid, body):
    return fid + struct.pack(">I", len(body)) + b"\0\0" + body
def chap(eid, start, end, title):
    sub = frame(b"TIT2", b"\1\xff\xfe" + title.encode("utf-16-le") + b"\0\0") if title else b""
    return frame(b"CHAP", eid + b"\0" + struct.pack(">IIII", start, end, 0xFFFFFFFF,
                                                    0xFFFFFFFF) + sub)
frames = frame(b"TIT2", b"\0Book") + chap(b"c1", 800, 1500, "Second part") \
    + chap(b"c0", 0, 800, "Opening") + chap(b"c2", 1500, 2000, None)
mp3 = open("chapters.mp3", "rb").read()
skip = 10 + sum((b & 0x7F) << s for b, s in zip(mp3[6:10], (21, 14, 7, 0)))
open("chapters-v23.mp3", "wb").write(b"ID3\3\0\0" + syncsafe(len(frames)) + frames + mp3[skip:])

# Nero's chapter list in the movie's user data, which ffmpeg's M4A writer puts after the media.
def find(data, at, end, kind):
    while at < end:
        size = int.from_bytes(data[at:at + 4], "big")
        if data[at + 4:at + 8] == kind:
            return at, size
        at += size
plain = open("chapters-plain.m4a", "rb").read()
for version in (0, 1):
    d = bytearray(plain)
    moov, moov_size = find(d, 0, len(d), b"moov")
    udta, udta_size = find(d, moov + 8, moov + moov_size, b"udta")
    entries = [(0, "Opening"), (8_000_000, "Second part"), (15_000_000, "Lëtzte")]
    body = bytes([version, 0, 0, 0]) + (b"\0" * 4 if version == 1 else b"") + bytes([3])
    for start, name in entries:
        body += struct.pack(">QB", start, len(name.encode())) + name.encode()
    atom = struct.pack(">I", 8 + len(body)) + b"chpl" + body
    d[udta + udta_size:udta + udta_size] = atom
    struct.pack_into(">I", d, udta, udta_size + len(atom))
    struct.pack_into(">I", d, moov, moov_size + len(atom))
    open("chapters-nero%d.m4a" % version, "wb").write(d)
PY
rm chapters-plain.m4a
# FLAC comment chapters as a tagger might leave them: numbers out of time order, and one number's
# start and name each given twice, written by hand in place of ffmpeg's comment block.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i "$tone2" -c:a flac chapters-plain.flac
python3 - <<'PY'
import struct

fields = ["CHAPTER000=00:00:00.000", "CHAPTER000NAME=Opening", "CHAPTER002=00:00:00.500",
          "CHAPTER002NAME=Earlier", "CHAPTER001=00:00:00.800", "CHAPTER001=00:00:01.200",
          "CHAPTER001NAME=First", "CHAPTER001NAME=Later"]
comments = struct.pack("<I", 4) + b"test" + struct.pack("<I", len(fields))
for field in fields:
    comments += struct.pack("<I", len(field.encode())) + field.encode()
d = open("chapters-plain.flac", "rb").read()
at, blocks = 4, []
while True:
    head, size = d[at], int.from_bytes(d[at + 1:at + 4], "big")
    blocks.append((head & 0x7F, d[at + 4:at + 4 + size]))
    at += 4 + size
    if head & 0x80:
        break
out = b"fLaC"
for i, (kind, body) in enumerate(blocks):
    body = comments if kind == 4 else body
    out += bytes([kind | (0x80 if i == len(blocks) - 1 else 0)]) + len(body).to_bytes(3, "big")
    out += body
open("chapters-twice.flac", "wb").write(out + d[at:])
PY
rm chapters-plain.flac
for name in chapters.mp3 chapters-v23.mp3 chapters.flac chapters.ogg chapters-nero0.m4a \
  chapters-nero1.m4a ../../../pieria-mkv/tests/files/h264-aac-srt.mkv chapters-twice.flac; do
  echo "${name##*/}"
  ffprobe -v error -show_entries chapter=start_time,end_time:chapter_tags=title \
    -of csv=p=0 "$name"
done > chapters-ffprobe.txt
