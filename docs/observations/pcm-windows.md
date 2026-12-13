# Windows of decoded audio, as ffmpeg cuts them

Melete reads raw PCM from ffmpeg in two jobs: a window of an episode's first audio track for
intro, credit and recap fingerprints (`-ss S -t L -i FILE -map 0:a:0 -vn -sn -dn -ac 1 -ar 8000
-f s16le pipe:1`, its start and length written with three decimals), and a whole music track at
its own layout as `f32le`, split beside `loudnorm` (`decoding.rs`). What follows was learned from
ffmpeg 9.0.2's output alone, as a black box, on ramps whose every sample is its place in the
stream (16-bit WAV at 44.1 and 48 kHz, the same in FLAC, in Matroska and in MP4), and on pink
noise with a tone, coded as AAC, AC-3, E-AC-3, Opus, Vorbis and MP3 in their own files, Matroska,
MP4 and MPEG-TS, compared by cross-correlation with the source and with whole-file decodes.

## Where a window starts and how long it is

With `-ss` and `-t` before `-i`, at the stream's own rate:

- The first sample is the one nearest the start, halves up: `-ss 7.215` at 44.1 kHz
  (318,181.5) starts at sample 318,182; `-ss 1.344` (59,270.4) at 59,270; `-ss 0.939` (41,409.9)
  at 41,410. On 50 windows at 44.1 and 48 kHz, every start was `⌊S · rate + ½⌋`.
- The window holds the samples its length makes, rounded the same way, whatever the start:
  `-ss 6.516 -t 3.946` at 44.1 kHz (174,018.6) gave 174,019 samples, though the start and end
  rounded on their own would give 174,018. On the same 50 windows, every count was
  `⌊L · rate + ½⌋`, or what was left of the stream.
- In WAV, FLAC and MP4 the window's samples were the ramp's, exactly: the first sample was its
  place. In Matroska, whose times are whole milliseconds, the first sample was up to 4 samples
  off at 44.1 kHz (−4, −2, −1 and +3 were seen), and the count up to 2 more than the length
  makes, or 1 more than the stream holds at its end: ffmpeg places blocks by their times.
- At the start of a Matroska file whose first audio block is timed before 0 (AC-3, AAC and Opus
  as ffmpeg writes them, an encoder's delay counted back from 0), `-ss 0` gave a frame fewer
  samples than decoding the whole file did (1,536 of AC-3, 1,016 of AAC, 1,008 of Opus at 48
  kHz) and different first samples; and in an AAC M4A file with an edit list, every window came
  out short by 348 to 1,024 samples and moved by up to a frame. Neither happens where ffmpeg
  decodes the whole stream.
- In MPEG-TS, AAC windows from 7.25, 12.345 and 25 s were 8 samples off at 48 kHz from where
  decoding the whole stream put them.

## Resampled

With `-ar 8000` as well (Melete's case), on 100 windows with starts and lengths in whole
milliseconds from 32, 44.1, 22.05 and 96 kHz, every window held `L · 8000` samples, which is
whole: ⌈L · 8000⌉. A window reaching the stream's end held ⌈R · 8000 ÷ rate⌉ for the R samples
left. The output's samples fall on 8 kHz steps from the window's first input sample: where that
sample was half a sample after the start (`-ss 12.345` at 44.1 kHz, 544,414.5), outputs anchored
on the start itself came 7 dB further from ffmpeg's than outputs anchored on the sample. A
constant input came out constant to the window's last sample. With starts and lengths in tenths
of milliseconds, the counts followed none of the rules tried: each missed about a quarter of 80
windows by one sample, either way.

## Channels and sample formats

- `-ac 1` to 16 bits, from 16-bit or float stereo: each side at ½, so no output passes full
  scale (16,384 and 0 gave 8,192); from 16-bit samples rounded halves up (1 and 0 gave 1, 3 and
  0 gave 2). To `f32le` the weights are √½, unscaled: 0.5 and 0 gave 0.3536, 1 and 1 gave 1.4142.
  `docs/observations/downmix.md` has the weights for more channels.
- Integers as `f32le`: `x ÷ 2^(bits − 1)`, exactly, for 16 and 24 bits.
- 24-bit integers to 16 bits: the low byte dropped, rounding down (128 gave 0, 256 gave 1,
  −1 gave −1, −384 gave −2).
- Floats to 16 bits, one channel kept: `x · 32768` rounded to the nearest, halves up (0.5, 1.5
  and 2.5 steps gave 1, 2 and 3; −0.5 and −1.5 gave 0 and −1), held within 16 bits. After
  `-ac 1` folded two float channels, a half step gave 0, so that path rounds halves otherwise.
- With the channels kept, they come in the order of ffmpeg's layout, which is WAVE's mask order.
