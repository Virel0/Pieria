# What Pieria makes of many kinds of files, against ffmpeg, 2026-12-29

`bench/compare.py` asks how fast; this comparison asks only whether the answers are the same, on
many small files that differ in the ways files in real libraries do. It found six mistakes, now
fixed, and some smaller ones, fixed since. The differences that stand are explained below.

| Files | Variants | Compared | Same | As documented | Not handled | Open |
|---|---|---|---|---|---|---|
| Video | 156 | 1,574 | 1,343 | 115 | 116 | 0 |
| Sound | 90 | 876 | 557 | 237 | 82 | 0 |
| Subtitles, tags and tracks | 25 | 280 | 219 | 49 | 12 | 0 |
| Cuts of a film | 24 | 252 | 183 | 60 | 9 | 0 |
| Together | 295 | 2,982 | 2,302 | 461 | 219 | 0 |

The first run, after the six fixes, had 70 open. Each is fixed since or explained here.

"As documented" are differences a decision or observation in `docs/`, or this page, explains; the
tables the script writes name which. "Not handled" is status 4, on which a host runs ffmpeg.

## Method

    python3 bench/correctness.py --pieria target/release/pieria --out DIR --workers 12 [--film CLIPS]

- **The files** are written by ffmpeg 9.0.2 from its synthetic sources, 2 to 4 seconds each, as
  `bench/correctness_files.py` lists them. `--film` adds 4-second cuts of `bench/compare_files.py`'s
  clips of Sintel, a freely licensed film. Damaged files have six places of 24 random bytes in
  their second half, always the same ones.
- **The jobs:** the probe's fields and keyframes against ffprobe's; copies into HLS (MPEG-TS and
  fMP4) and Matroska packet by packet, their bytes, times and durations; decoded pictures and sound
  against ffmpeg's; conversions of sound; transcodes on the processor to H.264 in HLS and H.265 in
  one MP4 file (picture count, times, SSIM, size, colour tags, where the sound starts and ends);
  subtitles as text and pictures; fonts; and copies, transcodes and sound from a point midway.
- **ffmpeg is told to be exact** where its default is an approximation: its floating-point IDCT for
  MPEG-1 and 2, libopus for Opus, and an encoder time base of 1/90000 s, as in one of a frame's
  length it rounds the pictures' times.
- **A run** takes 126 seconds on 16 arm64 cores with 12 at work, 46 seconds for the longest of its
  four groups; `--group`, `--only` and `--job` run a part.

## Fixed

- Vorbis with a codec delay in Matroska or WebM lost its first 1,024 samples.
- A fragmented MP4 whose edit list was written before its length was known had no sound.
- H.264 read from the middle of an open GOP lost pictures up to the next keyframe: a B picture in
  four with a B-pyramid.
- A damaged AAC or MPEG audio frame within the last 64 KB of a raw file ended the file there.
- All-intra H.264 in Matroska couldn't be copied.
- A transport stream's length left out sound that went on after the video.

Since then:

- What an edit list cuts from an MP4 was shown again when the file was transcoded into one file: 98
  pictures became 186 for a clip cut without encoding, the first 3.6 seconds without sound. A cut at
  the end, which no file here has, was shown too.
- H.264 from the processor's encoder didn't say what its colours are, so full-range video and BT.709
  at small sizes were shown wrong from a transport stream (SSIM 0.948 against 0.991).
- Film in H.264 coded as a sequence that may hold fields was reported interlaced, and so might be
  deinterlaced for nothing. The first picture tells now: of 160 H.264 conformance streams whose first
  picture ffprobe shows, 157 agree, and the other three give a frame's two fields different times,
  which makes them fields (H.264, D.2.3).
- The probe left out an AVI file's title, date and other texts.
- Parts of an H.264 picture lost to damage were copied from the same place in the picture before, which
  showed wherever something moved. They follow the motion around them now. Against the pictures of
  the undamaged file, those that differ, on average:

  | file | ffmpeg | Pieria before | Pieria |
  |---|---|---|---|
  | `h264-damaged.mkv`, 47 pictures | 19.1 dB | 21.3 dB | 26.3 dB |
  | `h264-damaged.ts`, 35 pictures | 24.8 dB | 36.2 dB | 36.2 dB |
  | `h264-damaged.mp4`, 23 pictures | 15.4 dB | 15.4 dB | 15.4 dB |

  Of nine clips of other tests, each damaged in six ways, Pieria is ahead in seven and behind by 0.2 and
  1.0 dB in two; before, it was behind in five, by up to 4.4 dB.
- Rotated video was transcoded unturned, so a phone's upright video came out on its side, and the
  probe didn't report a display matrix. Pictures are now turned as ffmpeg turns them
  (`docs/decisions/picture-turning.md`). Run again, all 48 comparisons of the variants
  `h264-rotated-90.mp4`, `h264-rotated-180.mp4`, `h264-rotated-90.mkv` and `h264-flipped.mov` are the
  same as ffmpeg's; before, their 8 transcodes from the start weren't.

## Explained here

ffmpeg is the odd one in these:

- **B-frames in AVI**, which stores no times: ffmpeg's transcodes show the first picture one or two
  frames late against the sound. Pieria counts pictures from the stream's start.
- **DVD's LPCM:** ffmpeg times the packets to the 90 kHz tick and the sound ends up 80 samples off.
- **Matroska with times before 0:** ffmpeg's own copy into MPEG-TS and Matroska fails, and it drops
  the sound before 0. Pieria keeps both, at the file's times.
- **MP4 that starts with an empty edit of 10 s** lasts 14 s, as the movie header says (QuickTime File
  Format, "Movie header atom": the longest track with its edits); ffprobe gives the 4 s after it.
- **WebVTT with braces:** ffmpeg passes cues through ASS, whose escapes end up in the text (`{}top`
  becomes `\{{}}top`). WebVTT gives braces no meaning.
- **HEVC coded as fields** is progressive to ffprobe's stream line, though it marks all 100 of the
  frames interlaced.
- **4:0:0 H.264** is reported as 4:2:0, since that's what ffmpeg decodes it to.
- **TrueHD in a transport stream** gets a second, empty AC-3 stream from ffprobe.
- **An M4A file with chapters** can't be copied whole into Matroska by ffmpeg, which stops at the
  chapters' text track.
- **An MP4 whose subtitles last longest** has the length its movie header says, 3.75 s; ffprobe gives
  the video's 2.7 s. Variant `text-mov-edit.mp4`.

Neither is wrong in these:

- **`decode` writes every picture**, also those an MP4's edit list cuts
  (`docs/decisions/gpu-decode-containers.md`).
- **Sound asked for from within a gap** starts after it, in both, and is the same to 130 dB. The
  comparison looks for it 0.1 s off. Variant `h264-gap.mkv`, job `sound from 1.7 s`.

- **Files cut short:** Pieria leaves out a last frame that isn't whole, 26 to 40 ms of MP3, AC-3 or
  MPEG-4 Part 2; ffmpeg decodes what's there of it. Pieria gives a cut fragmented MP4 the length of
  what it holds, 2.7 s, and ffprobe the 4.1 s its header states. Sound from a program stream cut midway
  starts one AC-3 frame earlier from Pieria. The same goes for a last frame that is damaged, in
  `hevc-damaged.mkv`.
- **An M4A file's cover and tags** aren't carried into Matroska (`docs/decisions/matroska-copy.md`).
- **Damaged video** is made up for differently. The comparison's own figures for it (SSIM 0.91 against
  0.99) say little, as they are against the pictures ffmpeg makes of the damaged file. Variants
  `h264-damaged.*` and `mpeg2-damaged.ts`; against the undamaged file, see "Since then" for H.264; the
  15 MPEG-2 pictures damaged are at 44.9 dB from Pieria and 40.3 dB from ffmpeg, on average.
- **Damaged MP3** decodes the same, but its loud errors are clipped otherwise by the encoders.
- **Copies of an MP4 cut at its start without encoding** hold the pictures from the keyframe before the
  cut, in both, as the pictures after it need them. Pieria keeps the sound that goes with those
  pictures; ffmpeg keeps its last second and leaves the first 2.6 s of a film clip silent. Pieria
  places pictures by the time the file's edit gives them; ffmpeg moves the first one after the cut to
  0, and in the test file every picture 33 ms ahead of its sound. Variants `film-h264.mp4`,
  `film-hevc.mp4` and `h264-edit-cut.mp4`.
- **HE-AACv2 is mono after a seek** until the next parametric stereo header, in both: over seven
  starting points in one file for 0 to 0.84 s from Pieria, and 0.84 to over 1.6 s from ffmpeg. The
  comparison finds them apart in between. Variant `heaacv2.m4a`, job `sound from 1.7 s`.
- **Sound stored after a keyframe but from before a gap in the file** is in that keyframe's segment in
  a copy from the start, as in ffmpeg's, and not in one that starts there: it's over a second before
  what is shown. Variant `h264-gap.mkv`.
- **HE-AAC after a seek** matches to 35 dB: where its noise sequence is depends on the frame decoding
  started at.
- **MP3 cut from the middle of a stream:** its first two or three frames need bits from frames that
  are gone, and the two decoders make something else of them; after those they agree.
- **LAME turns everything down** to 0.95, by 0.45 dB; Pieria's MP3 encoder doesn't.
- **Times that Matroska rounded to milliseconds:** ffmpeg and Pieria round them back within 8 samples,
  or a third of a millisecond, of each other. A pixel shape within a pixel of square is square to
  Pieria.
- **Names:** Pieria gives a codec it doesn't know by its code (`WMV2`, `0x0161`, `A_MLP`), and names
  chapter tracks `mov_text`. The level of a stream whose size changes is its first part's.
- **FLAC cut from the middle of a stream** starts at 0; ffprobe starts it at its first frame's number.

## Not covered

GPU decoding and encoding, burnt-in subtitles, tone mapping, Dolby Vision, VC-1 (no free encoder
makes a test file), Atmos and DTS-HD (ffmpeg writes neither), MPEG-4 Part 2 decoded on its own (only
its transcodes are compared, by SSIM), playback in players, and files over 4 seconds, so drift over
a film's length wouldn't show.
