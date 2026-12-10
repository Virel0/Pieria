#!/bin/sh
# Makes the AVI files the tests read, with ffmpeg's AVI writer run as a black box: test
# pictures and tones, half a second or less, nothing from a real library. Some are then changed
# by hand, as writers other than ffmpeg leave files: without an index, with an index that points
# nowhere, with an index counting from the file's start, and cut short. Beside them,
# expected.txt lists every packet ffprobe reads from each file: its stream, its time in the
# stream's ticks (the decode time for video, whose presentation time ffprobe leaves unset), its
# size and whether it's a keyframe. Run it from this folder; the files are committed, so this is
# only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y'

# make NAME VIDEO-SOURCE AUDIO-SOURCE [FFMPEG OPTIONS...]
make() {
  name=$1 video=$2 audio=$3
  shift 3
  # shellcheck disable=SC2086
  ffmpeg $quiet -f lavfi -i "$video" -f lavfi -i "$audio" "$@" "$name"
}

make h264-mp3.avi testsrc2=size=64x48:rate=25:duration=0.48 sine=frequency=440:sample_rate=44100:duration=0.48 \
  -c:v libx264 -bf 2 -g 6 -pix_fmt yuv420p -c:a libmp3lame -b:a 32k
make h264-aac.avi testsrc2=size=64x48:rate=30000/1001:duration=0.5 sine=frequency=440:sample_rate=48000:duration=0.5 \
  -c:v libx264 -bf 3 -g 8 -pix_fmt yuv420p -c:a aac -ac 2 -b:a 64k
# HEVC in open groups of pictures, x265's default: an IDR picture, then a CRA picture whose
# RASL pictures are shown before it. Then closed ones, the second keyframe an IDR picture that
# may have RADL pictures shown before it. ffmpeg's AVI writer names HEVC only when told to.
make hevc-mp3.avi testsrc2=size=64x48:rate=25:duration=0.48 sine=frequency=440:sample_rate=44100:duration=0.48 \
  -c:v libx265 -tag:v HEVC -x265-params log-level=error:bframes=3:keyint=6:info=0 -pix_fmt yuv420p \
  -c:a libmp3lame -b:a 32k
make hevc-aac.avi testsrc2=size=64x48:rate=30000/1001:duration=0.5 sine=frequency=440:sample_rate=48000:duration=0.5 \
  -c:v libx265 -tag:v HEVC -x265-params log-level=error:bframes=3:keyint=8:open-gop=0:radl=2:info=0 \
  -pix_fmt yuv420p -c:a aac -ac 2 -b:a 64k
make mpeg4-ac3.avi testsrc2=size=64x48:rate=25:duration=0.48 sine=frequency=440:sample_rate=48000:duration=0.48 \
  -c:v mpeg4 -vtag XVID -bf 2 -g 6 -c:a ac3 -b:a 64k
make mjpeg-pcm.avi testsrc2=size=32x24:rate=25:duration=0.12 sine=frequency=440:sample_rate=8000:duration=0.12 \
  -c:v mjpeg -c:a pcm_s16le
# Six channels make ffmpeg write WAVEFORMATEXTENSIBLE.
make mjpeg-pcm-5.1.avi testsrc2=size=32x24:rate=25:duration=0.04 sine=frequency=440:sample_rate=8000:duration=0.04 \
  -c:v mjpeg -c:a pcm_s16le -ac 6
# Frames 5 to 7 left out: ffmpeg writes an empty chunk in each one's place.
ffmpeg $quiet -f lavfi -i testsrc2=size=64x48:rate=25:duration=0.48 -vf "select='not(between(n\,5\,7))'" \
  -fps_mode passthrough -c:v mpeg4 -g 100 dropped.avi

# The h264-mp3 file changed by hand.
python3 - <<'PY'
import struct

src = open('h264-mp3.avi', 'rb').read()
idx1 = src.index(b'idx1')
movi = src.index(b'movi')
count = struct.unpack_from('<I', src, idx1 + 4)[0] // 16

# No index: the idx1 chunk renamed JUNK, which readers skip.
data = bytearray(src)
data[idx1:idx1 + 4] = b'JUNK'
open('noindex.avi', 'wb').write(data)

# An index whose offsets point 100 bytes past their chunks.
data = bytearray(src)
for i in range(count):
    at = idx1 + 8 + 16 * i + 8
    struct.pack_into('<I', data, at, struct.unpack_from('<I', data, at)[0] + 100)
open('broken-index.avi', 'wb').write(data)

# An index counting from the file's start, as some writers count.
data = bytearray(src)
for i in range(count):
    at = idx1 + 8 + 16 * i + 8
    struct.pack_into('<I', data, at, struct.unpack_from('<I', data, at)[0] + movi)
open('absolute-index.avi', 'wb').write(data)

# Cut short three fifths of the way through its data, idx1 lost with it.
open('truncated.avi', 'wb').write(src[:movi + (idx1 - movi) * 3 // 5])

# Five frames dropped after the second, as a writer marks them: an empty video chunk each, and
# no index, so the walk of the data finds them.
movi_list = movi - 8
second = src.index(b'00dc', src.index(b'00dc', movi) + 8)
size = struct.unpack_from('<I', src, second + 4)[0]
after = second + 8 + size + (size & 1)
empty = b'00dc' + bytes(4)
data = bytearray(src[:after] + empty * 5 + src[after:idx1])
struct.pack_into('<I', data, movi_list + 4, struct.unpack_from('<I', data, movi_list + 4)[0] + 40)
struct.pack_into('<I', data, 4, len(data) - 8)
open('h264-dropped.avi', 'wb').write(data)
PY

# Parameter sets only in the first keyframe, as encoders that repeat none leave them, and no
# setup data, as ffmpeg's AVI writer leaves none: H.264 in open groups of pictures (x264's
# open-gop), and hevc-mp3.avi's HEVC, each later keyframe's sets turned into filler data units
# of the same size (H.264's type 12, HEVC's type 38), which decoders skip.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i testsrc2=size=64x48:rate=25:duration=1 -c:v libx264 -bf 3 -g 12 \
  -x264-params open-gop=1 -pix_fmt yuv420p open-gop.avi
python3 - <<'PY'
import struct


def filled(src, dst, sets, filler):
    data = bytearray(open(src, 'rb').read())
    at, end, first = data.index(b'movi') + 4, data.index(b'idx1'), True
    while at + 8 <= end:
        cid, size = data[at:at + 4], struct.unpack_from('<I', data, at + 4)[0]
        if cid == b'LIST':
            at += 12
            continue
        if cid == b'00dc' and size:
            body = range(at + 8, at + 8 + size)
            heads = [i + 3 for i in body if data[i:i + 3] == b'\0\0\1' and i + 3 < body.stop]
            found = [h for h in heads if sets(data[h])]
            if found and not first:
                for h in found:
                    data[h] = filler(data[h])
            first = first and not found
        at += 8 + size + (size & 1)
    open(dst, 'wb').write(data)


filled('open-gop.avi', 'h264-first-sets.avi', lambda h: h & 0x1F in (7, 8),
       lambda h: (h & 0x80) | 12)
filled('hevc-mp3.avi', 'hevc-first-sets.avi', lambda h: (h >> 1) & 0x3F in (32, 33, 34),
       lambda h: (h & 0x81) | (38 << 1))
PY
rm open-gop.avi

: > expected.txt
for f in h264-mp3 h264-aac hevc-mp3 hevc-aac h264-first-sets hevc-first-sets mpeg4-ac3 mjpeg-pcm mjpeg-pcm-5.1 dropped h264-dropped noindex broken-index absolute-index truncated; do
  echo "file $f.avi" >> expected.txt
  # A packet the file cuts short ffprobe marks corrupt (C): Pieria leaves it out.
  ffprobe -v error -show_packets -of csv=p=0 \
    -show_entries packet=stream_index,pts,dts,size,flags "$f.avi" |
    awk -F, '$5 !~ /C/ { t = ($2 == "N/A") ? $3 : $2; print $1, t, $4, ($5 ~ /K/) ? "K" : "-" }' >> expected.txt
done

# expected-shown.txt: where each H.264 and HEVC frame's data starts, in the order ffmpeg's
# decoder shows them, one file a line.
: > expected-shown.txt
for f in h264-mp3 h264-aac hevc-mp3 hevc-aac h264-first-sets hevc-first-sets; do
  printf '%s.avi' "$f" >> expected-shown.txt
  ffprobe -v error -select_streams v -show_entries frame=pkt_pos -of csv=p=0 "$f.avi" |
    cut -d, -f1 | tr '\n' ' ' | sed 's/^/ /; s/ $//' >> expected-shown.txt
  echo >> expected-shown.txt
done
