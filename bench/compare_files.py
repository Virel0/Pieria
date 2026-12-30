#!/usr/bin/env python3
"""Makes the files `compare.py` runs over, from one film: ffmpeg cuts a clip out of it and writes
it again in each codec and container. Use a film whose licence allows it, with a picture at least
1280 wide and 5.1 sound. Files already there are kept. What the ffmpeg here can't write is left
out and named at the end, and `compare.py` leaves out the jobs that need it.

    python3 bench/compare_files.py --film FILM --out DIR
"""
import argparse
from pathlib import Path
import subprocess
import sys

SECONDS = 30
MUSIC_SECONDS = 180
FONT = Path(__file__).resolve().parent.parent / "crates/pieria-ass/fonts/NotoSans-Regular.ttf"
# Film light put into HDR10's curve and colours, at 1000 nits.
TO_HDR = ("setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv,"
          "zscale=t=linear:npl=200,format=gbrpf32le,"
          "zscale=t=smpte2084:p=bt2020:m=bt2020nc:r=tv,format=yuv420p10le")
HDR_TAGS = ("hdr10=1:repeat-headers=1:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:"
            "master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,50)"
            ":max-cll=1000,400:log-level=error")


def clock(seconds, comma):
    ms = round(seconds * 1000)
    text = f"{ms // 3600000:02}:{ms // 60000 % 60:02}:{ms // 1000 % 60:02}"
    return f"{text},{ms % 1000:03}" if comma else f"{text[1:]}.{ms % 1000 // 10:02}"


def subtitles(out):
    """A line every two seconds, as SubRip and as ASS."""
    lines = [(n * 2 + 0.2, n * 2 + 1.8, f"Line {n + 1}, said quietly") for n in range(SECONDS // 2)]
    (out / "lines.srt").write_text("".join(
        f"{n}\n{clock(a, True)} --> {clock(b, True)}\n<i>{text}</i>\n\n"
        for n, (a, b, text) in enumerate(lines, 1)))
    (out / "lines.ass").write_text(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, "
        "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, "
        "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
        "Style: Default,Noto Sans,64,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,"
        "0,0,1,3,1,2,60,60,60,1\n\n[Events]\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        + "".join(f"Dialogue: 0,{clock(a, False)},{clock(b, False)},Default,,0,0,0,,{text}\n"
                  for a, b, text in lines))


def recipes(film, out):
    """Each file's name and the ffmpeg arguments that make it, those others are made of first."""
    clip = ["-ss", "120", "-t", str(SECONDS), "-i", film]
    sound = ["-ss", "60", "-t", str(MUSIC_SECONDS), "-i", film, "-map", "0:a:0", "-vn"]
    video = [*clip, "-map", "0:v:0", "-map", "0:a:0"]
    wide = ["-vf", "scale=1920:-2,format=yuv420p"]
    wide10 = ["-vf", "scale=1920:-2,format=yuv420p10le"]
    quiet = ["-x265-params", "log-level=error"]
    copy = ["-i", str(out / "h264.mkv"), "-map", "0", "-c", "copy"]
    ac3 = ["-c:a", "ac3", "-b:a", "448k"]
    x264 = ["-c:v", "libx264", "-preset", "fast", "-crf", "19", "-g", "96"]
    x265 = ["-c:v", "libx265", "-preset", "veryfast", "-crf", "20", "-g", "96"]
    yield "h264.mkv", [*video, *wide, *x264, "-c:a", "aac", "-b:a", "384k"]
    yield "h264.mp4", [*copy, "-movflags", "+faststart"]
    yield "h264.ts", copy
    yield "h264.m2ts", copy
    yield "h264-10.mkv", [*video, *wide10, *x264, *ac3]
    yield "hevc.mkv", [*video, *wide, *x265, *quiet, *ac3]
    yield "hevc.mp4", ["-i", str(out / "hevc.mkv"), "-map", "0", "-c", "copy", "-tag:v", "hvc1"]
    yield "hevc-10.mkv", [*video, *wide10, *x265, *quiet, *ac3]
    yield "hdr10.mkv", [*video, "-vf", "scale=1920:-2," + TO_HDR, *x265, "-x265-params", HDR_TAGS,
                        *ac3]
    yield "av1.mkv", [*video, *wide10, "-c:v", "libsvtav1", "-preset", "8", "-crf", "28", "-g",
                      "96", "-svtav1-params", "film-grain=0", *ac3]
    yield "vp9.webm", [*video, *wide, "-c:v", "libvpx-vp9", "-b:v", "5M", "-deadline", "realtime",
                       "-cpu-used", "6", "-row-mt", "1", "-g", "96", "-ac", "2", "-c:a", "libopus"]
    yield "vp8.webm", [*video, *wide, "-c:v", "libvpx", "-b:v", "8M", "-deadline", "realtime",
                       "-cpu-used", "4", "-g", "96", "-ac", "2", "-c:a", "libvorbis"]
    yield "mpeg2.mpg", [*video, "-vf", "scale=720:480,setdar=16/9,format=yuv420p", "-r",
                        "30000/1001", "-c:v", "mpeg2video", "-b:v", "6M", "-maxrate", "8M",
                        "-bufsize", "1835k", "-g", "15", "-bf", "2", *ac3, "-f", "vob"]
    yield "mpeg2.ts", [*video, *wide, "-c:v", "mpeg2video", "-b:v", "15M", "-g", "12", "-bf", "2",
                       *ac3]
    yield "mpeg4.avi", [*video, "-vf", "scale=720:-2,format=yuv420p", "-c:v", "mpeg4", "-vtag",
                        "XVID", "-q:v", "3", "-bf", "2", "-ac", "2", "-c:a", "libmp3lame"]
    yield "mpeg1.mpg", [*video, "-vf", "scale=352:240,format=yuv420p", "-r", "30000/1001", "-c:v",
                        "mpeg1video", "-b:v", "1150k", "-ac", "2", "-ar", "44100", "-c:a", "mp2"]
    yield "wmv.wmv", [*video, "-vf", "scale=720:-2,format=yuv420p", "-c:v", "wmv2", "-b:v", "3M",
                      "-ac", "2", "-c:a", "wmav2"]
    yield "subs.mkv", ["-i", str(out / "h264.mkv"), "-i", str(out / "lines.srt"), "-i",
                       str(out / "lines.ass"), "-map", "0", "-map", "1", "-map", "2", "-c", "copy",
                       "-c:s:0", "srt", "-c:s:1", "ass", "-attach", str(FONT), "-metadata:s:t",
                       "mimetype=font/ttf"]
    stereo = [*sound, "-ac", "2", "-ar", "44100", "-sample_fmt", "s16"]
    yield "music.flac", [*stereo, "-c:a", "flac"]
    song = ["-i", str(out / "music.flac"), "-map", "0:a"]
    yield "music.wav", [*song, "-c:a", "pcm_s16le"]
    yield "music-alac.m4a", [*song, "-c:a", "alac"]
    yield "music-aac.m4a", [*song, "-c:a", "aac", "-b:a", "256k"]
    yield "music.mp3", [*song, "-c:a", "libmp3lame", "-b:a", "320k"]
    yield "music.opus", [*song, "-c:a", "libopus", "-b:a", "160k"]
    yield "music.ogg", [*song, "-c:a", "libvorbis", "-q:a", "6"]
    yield "music.wv", [*song, "-c:a", "wavpack"]
    yield "sound-ac3.mka", [*sound, *ac3]
    yield "sound-eac3.mka", [*sound, "-c:a", "eac3", "-b:a", "640k"]
    yield "sound-dts.mka", [*sound, "-c:a", "dca", "-strict", "-2", "-b:a", "1536k"]
    yield "sound-truehd.mka", [*sound, "-c:a", "truehd", "-strict", "-2"]


def damage(source, target, every, length):
    """A copy with `length` bytes overwritten in each `every`, the first left whole."""
    data = bytearray(source.read_bytes())
    for at in range(every, len(data) - length, every):
        data[at:at + length] = bytes((at // every * 37 + n * 101) % 256 for n in range(length))
    target.write_bytes(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--film", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    subtitles(args.out)
    left_out = []
    for name, made in recipes(args.film, args.out):
        path = args.out / name
        if path.exists():
            continue
        # Written under another name first, so a file cut short is never taken for whole.
        part = args.out / f"making-{name}"
        done = subprocess.run([args.ffmpeg, "-nostdin", "-v", "error", "-y", *made, str(part)],
                              capture_output=True, text=True)
        if done.returncode == 0:
            part.rename(path)
            print(name, path.stat().st_size, flush=True)
        else:
            part.unlink(missing_ok=True)
            said = done.stderr.strip().splitlines() or ["no reason given"]
            left_out.append(f"{name}: {said[0][:160]}")
    if (args.out / "h264.ts").exists():
        damage(args.out / "h264.ts", args.out / "damaged.ts", 2_000_000, 188 * 3)
    if (args.out / "h264.mkv").exists():
        damage(args.out / "h264.mkv", args.out / "damaged.mkv", 3_000_000, 400)
        whole = (args.out / "h264.mkv").read_bytes()
        (args.out / "cut-short.mkv").write_bytes(whole[:len(whole) * 2 // 3])
    for line in left_out:
        print("left out:", line, file=sys.stderr)


if __name__ == "__main__":
    main()
