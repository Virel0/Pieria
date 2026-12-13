# Trailer levelling through `loudnorm`, as ffmpeg does it

Melete levels a trailer's sound in two ffmpeg runs: `loudnorm=I=-24:TP=-2:LRA=11:print_format=json`
to measure it, then, when it's more than 1 LU off -24 LUFS, the same filter given the measured
values and `linear=true`, then `aresample=48000`, the sound encoded as AAC at 256 kbit/s, the
picture copied, the file written as MP4 with `+faststart` (`trailers/levels.rs`). What follows was
learned from ffmpeg 9.0.2 as a black box, on 30-second test trailers (320x180 H.264, AAC stereo at
48 kHz), measured afterwards with `pieria loudness` (EBU R 128, true peak by BS.1770's annex 2):

| Trailer | Measured | `loudnorm`'s mode | Out, after AAC |
|---|---|---|---|
| Loud and even | -14.96 LUFS, -4.82 dBTP, 0.2 LU | linear | -24.02 LUFS, -13.86 dBTP, 0.1 LU |
| Moderately dynamic | -22.68 LUFS, -11.81 dBTP, 4.8 LU | linear | -24.01 LUFS, -13.14 dBTP, 8.47 LU |
| Quiet with loud short peaks | -28.72 LUFS, -0.02 dBTP, 10.7 LU | dynamic | -25.63 LUFS, -1.65 dBTP, 2.88 LU |
| Wide range | -20.19 LUFS, -9.02 dBTP, 18.4 LU | dynamic | -24.03 LUFS, -12.89 dBTP, 14.37 LU |

The second pass's JSON names the mode it used (`normalization_type`). With `linear=true` it
applies one gain only where that gain keeps the true peak under the target and the measured
range under the target range; otherwise it falls back to its dynamic mode, which changes the gain
over time: the third trailer, which needed 4.7 dB and had peaks at 0 dBTP, came out 1.6 LU short
of the target, its peaks 0.35 dB over -2 dBTP after AAC, and its range squeezed from 10.7 to 2.9
LU; the fourth, whose range was over 11 LU, came out on target with its range cut from 18.4 to
14.4 LU.

The file: a file type box (`isom`, version 512, compatible `isom`, `iso2`, `avc1`, `mp41`), the
movie box (movie header, the video track, the sound track, user data with the encoder's name),
a `free` box, then the media data. The copied video's packets keep their times and flags.
