#!/bin/sh
# Makes the files the checks are tried on, with ffmpeg run as a black box: everything in them is
# made up here from sines, noise and a few invented lines. Each finding has a track that shows it
# and one that comes near and must not. Run it from this folder; the files are committed, so this
# is only needed to change them. ffmpeg's version changes the bytes but not what the tests read.
set -eu

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
make='ffmpeg -hide_banner -loglevel error -y'
quiet='-bitexact -fflags +bitexact'
# A picture every second, or every ten, all of them keyframes.
picture='testsrc2=size=32x32:rate=1'
video='-c:v mpeg2video -qscale:v 31 -g 1 -strict -2'
clusters='-cluster_time_limit 1000'

# --- Two dubs over the same music, and the original twice. ---
# A voice is a buzz whose pitch wanders, in syllables with pauses between; two speak different
# words. The music is chords that change as they speak.
voice() { # pitch, wander, rate of syllables, rate of pauses, shift
    echo "0.5*gt(sin(2*PI*$3*t+$5)+0.9*sin(2*PI*$4*t+$5),0.5)*(\
sin(2*PI*$1*3*t+9*sin(2*PI*$2*t))+0.8*sin(2*PI*$1*5*t+15*sin(2*PI*$2*t))\
+0.6*sin(2*PI*$1*9*t+27*sin(2*PI*$2*t))+0.4*sin(2*PI*$1*14*t+42*sin(2*PI*$2*t)))/2.8"
}
note='floor(mod(t*0.67*7,11))'
music="0.12*(sin(2*PI*220*pow(2,$note/12)*t)+0.7*sin(2*PI*554*pow(2,$note/12)*t)\
+0.5*sin(2*PI*1318*pow(2,$note/12)*t))/2.2"
original="$music+$(voice 131 0.7 3.1 0.43 0)"
dub="$music+$(voice 163 0.9 3.7 0.37 2)"
sound() { # expression, seconds
    echo "aevalsrc=exprs='$1':s=48000:d=$2"
}
$make -f lavfi -i "$picture:duration=32" -f lavfi -i "$(sound "$original" 32)" \
    -f lavfi -i "$(sound "$dub" 32)" \
    -filter_complex '[1]asplit[a][b];[b]adelay=250,volume=-6dB[later]' \
    -map 0:v -map '[a]' -map '[later]' -map 2:a $video \
    -c:a:0 aac -b:a:0 32k -c:a:1 libopus -b:a:1 24k -c:a:2 libopus -b:a:2 24k \
    -metadata:s:a:0 language=eng -metadata:s:a:1 language=fre -metadata:s:a:2 language=ger \
    $clusters $quiet dubs.mkv
$make -i dubs.mkv -t 16 -map 0:v -map 0:1 -map 0:3 -c copy $quiet dubs.mp4
$make -i dubs.mkv -t 16 -map 0:v -map 0:1 -map 0:3 -c copy $quiet dubs.ts
# Five seconds of the original in fragments of one.
$make -i dubs.mkv -t 5 -map 0:1 -c copy -frag_duration 1000000 -movflags empty_moov+delay_moov \
    $quiet fragments.mp4

# --- Silence, and a tone 50 dB down; sound only in the middle. ---
$make -f lavfi -i "$picture:duration=10" -f lavfi -i 'anullsrc=r=48000:cl=mono:d=10' \
    -f lavfi -i 'sine=frequency=440:sample_rate=48000:duration=10,volume=-32dB' \
    -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=10,volume='between(t,4,7)':eval=frame" \
    -map 0:v -map 1:a -map 2:a -map 3:a $video -c:a ac3 -b:a 32k -ar 48000 $clusters $quiet silent.mkv

# --- Damaged frames beside whole ones, sound that nothing in it checks, and a codec Pieria has no
# decoder for. ---
tone='sine=frequency=440:sample_rate=48000:duration=10'
$make -f lavfi -i "$tone" -c:a ac3 -b:a 32k "$work/whole.ac3"
$make -i "$work/whole.ac3" -c copy -bsf:a "noise=amount='if(eq(mod(n,16),9),1,0)'" \
    "$work/broken.mka"
$make -f lavfi -i "$picture:duration=10" -i "$work/whole.ac3" -i "$work/broken.mka" \
    -f lavfi -i "sine=frequency=440:sample_rate=8000:duration=10" \
    -map 0:v -map 1:a -map 2:a -map 3:a -map 3:a -c:a:0 copy -c:a:1 copy -c:a:2 pcm_u8 \
    -c:a:3 adpcm_ms $video $clusters $quiet damaged.mkv

# --- Made from an MP3 that stops at 16 kHz, and the same recording without, once as it was and
# once dull: noise in short bursts, quiet enough to take little room. ---
bursts="anoisesrc=color=white:sample_rate=48000:amplitude=0.008:seed=7:duration=16,\
volume='lt(mod(t,1),0.14)':eval=frame:precision=double"
$make -f lavfi -i "$bursts" -c:a pcm_s16le "$work/full.wav"
$make -i "$work/full.wav" -c:a libmp3lame -b:a 64k "$work/lossy.mp3"
$make -f lavfi -i "$picture:duration=16" -i "$work/full.wav" -i "$work/lossy.mp3" \
    -filter_complex '[1]asplit[full][d];[d]lowpass=f=11000:p=2,lowpass=f=11000:p=2[dull]' \
    -map 0:v -map 2:a -map '[full]' -map '[dull]' $video -c:a flac -compression_level 12 \
    -sample_fmt s16 $clusters $quiet cut-off.mkv

# --- Twelve minutes of subtitles. ---
head='[Script Info]
ScriptType: v4.00+
PlayResX: 640
PlayResY: 360

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Sans,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,1
Style: Song,Sans,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,0,8,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text'
lines() { # awk statements that call line(second, style, text)
    awk "function at(s) { return sprintf(\"0:%02d:%02d.00\", int(s / 60), s % 60) }
        function line(s, style, text) {
            print \"Dialogue: 0,\" at(s) \",\" at(s + 2) \",\" style \",,0,0,0,,\" text
        }
        BEGIN { $1 }" | sort -t, -k2,2
}
signs='for (s = 30; s < 70; s += 4) line(s, "Song", "{\\k20}la {\\k30}la");
    for (i = 0; i < 12; i++) { line(200, "Default", "{\\pos(" i * 9 ",40)}SHOP");
        line(500, "Default", "{\\pos(" i * 9 ",80)}STATION") }'
talk='for (m = 0; m < 12; m++) for (i = 0; i < 4; i++) line(m * 60 + 7 + i * 11, "Default", "Some words");'
few='line(65, "Default", "Hello"); line(300, "Default", "No"); line(650, "Default", "Goodbye");'
early='for (i = 0; i < 20; i++) line(5 + i * 11, "Default", "Some words");'
for track in signs talk few early; do
    case $track in
        signs) says=$signs ;;
        # Dialogue with the signs as well.
        talk) says="$talk $signs" ;;
        few) says=$few ;;
        early) says=$early ;;
    esac
    { echo "$head"; lines "$says"; } > "$work/$track.ass"
done
slow='testsrc2=size=32x32:rate=0.1:duration=720'
still='-c:v ffv1 -g 1'
$make -f lavfi -i "$slow" -i "$work/talk.ass" -i "$work/signs.ass" -i "$work/early.ass" \
    -map 0:v -map 1 -map 2 -map 3 $still -c:s:0 ass -c:s:1 ass -c:s:2 srt $quiet subtitles.mkv
# A film of few words, whose one track holds them all.
$make -f lavfi -i "$slow" -i "$work/few.ass" -map 0:v -map 1 $still -c:s srt $quiet \
    few-words.mkv
