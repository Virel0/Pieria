# Decoding VP9 through VA-API, as observed

`pieria gpu-decode --api vaapi` was run on 2026-12-16 with Intel's iHD driver 26.3.5 (libva
2.24.1), the binary built for x86-64 against glibc. Each stream's frames were written raw (NV12,
or P010 at 10 bits) and compared, frame by frame in output order, by MD5 with what ffmpeg's
software decoder puts out (`-f framemd5`), used as a black box.

The streams were made locally with ffmpeg's libvpx-vp9 encoder from generated pictures, each
checked to decode in ffmpeg without an error first:

| Streams | Frames | Exact |
|---|---|---|
| Profile 0, 352x288, two-pass with hidden alternate reference frames in superframes | 60 | 60 |
| Profile 0, 321x241 (odd) | 30 | 30 |
| Profile 2, 10 bits, 640x360 with hidden frames; 321x241 (odd) | 30 + 30 | 60 |
| Every frame a key frame | 20 | 20 |
| Lossless, 176x144 | 10 | 10 |
| Segmentation (`-aq-mode` 1 to 3), error resilient, `-frame-parallel 0` (8 and 10 bits) | 40 x 5 | 200 |
| Tiles: four columns at 1080p, 8 and 10 bits; four rows at 1080p | 20 x 3 | 60 |
| 1280x720 and 1920x1080, row multithreaded with tile columns | 60 + 120 + 600 | 780 |
| 16x16 | 10 | 10 |
| Three of them again from WebM (8-bit, 10-bit, 1080p) | 60 + 30 + 120 | 210 |

Every frame matched: 1,230 from 18 IVF streams and 210 from WebM. No run reported an error or
dropped a frame, and the kernel log showed no new GPU error. A 4:4:4 stream (profile 1) and a
12-bit one were refused before the driver was opened (exit status 4).

## Size and format changes at key frames

After review, the decoder closes its session and opens one for a key frame it doesn't fit
(larger, or another bit depth or profile), and `frame_context_idx` is given as 0 for intra and
error resilient frames, as 6.2 sets it. Every stream above was run again on 2026-12-16 with that
build, every frame exact again, and so was a stream of six of them joined at their key frames,
each part checked to decode in ffmpeg without an error first: 352x288, 1280x720, 640x360 at 10
bits, 321x241 at 8 and at 10 bits, and 16x16, 220 frames, all exact. ffmpeg decoded the joined
stream to the same pictures as its parts (its 10-bit parts compared at 10 bits).

ffmpeg's libvpx-vp9 encoder wrote no stream with quantizer deltas (`delta_q_y_dc`, `delta_q_uv_dc`,
`delta_q_uv_ac`) under any setting tried (`-aq-mode` 1 to 4, `-tune-content`, `-crf` 0 to 10,
10 bits, `-deadline best`), so those values are checked by unit tests only.

## Speed

The 600-frame 1920x1080 stream (9.3 MB, 4 tile columns), each three times, output discarded:

| | Wall | CPU (user + system) | Peak memory |
|---|---|---|---|
| `pieria gpu-decode --api vaapi -o /dev/null` | 2.27 to 2.29 s | 1.44 to 1.46 s | 33 MB |
| `ffmpeg -i STREAM -f null -` (software, its default threads, 4 cores) | 2.84 to 3.25 s | 6.48 to 7.39 s | 83 MB |

Pieria still copies each frame out of the GPU when the output is discarded.

## What wasn't covered

No stream had intra-only frames, `show_existing_frame`, or frames of different sizes: libvpx,
run through ffmpeg, wrote none of these here (ffmpeg rescales every frame to the first's size).
