#!/bin/sh
# Makes the Ogg files the tests read, with ffmpeg run as a black box on synthetic tones, a second
# or less each, nothing from a real library: Vorbis, Opus and FLAC streams, two Opus streams side
# by side, and two Vorbis files one after another (a chained file). Run it from this folder; the
# files are committed, so this is only needed to change them.
set -eu

quiet='-hide_banner -loglevel error -y'
# ffmpeg's own Vorbis encoder, experimental, writes stereo only; libvorbis where it's there.
if ffmpeg -hide_banner -encoders 2>/dev/null | grep -q libvorbis; then
  vorbis='-c:a libvorbis'
else
  vorbis='-c:a vorbis -strict -2'
fi

# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'sine=f=440:r=44100:d=0.5' -ac 2 -bitexact $vorbis vorbis.ogg
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'sine=f=440:r=48000:d=0.5' -bitexact -c:a libopus opus.opus
# Five channels and LFE, in Opus's mapping family 1.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'sine=f=440:r=48000:d=0.3' -af 'pan=5.1|c0=c0|c1=c0|c2=c0|c3=c0|c4=c0|c5=c0' \
  -bitexact -c:a libopus opus-51.opus
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'sine=f=440:r=48000:d=0.3' -bitexact -c:a flac flac.oga
# Two logical streams, their pages interleaved.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'sine=f=440:r=48000:d=0.5' -f lavfi -i 'sine=f=660:r=48000:d=0.4' \
  -map 0 -map 1 -bitexact -c:a libopus two-streams.opus
# A chained file: a second link, under another serial number, after the first's last page.
# shellcheck disable=SC2086
ffmpeg $quiet -f lavfi -i 'sine=f=550:r=44100:d=0.3' -ac 2 -bitexact $vorbis -serial_offset 7 link.ogg
cat vorbis.ogg link.ogg > chained.ogg
rm link.ogg
