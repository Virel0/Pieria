# A later transcode run's audio run-in, 2026-12-19

How long a run-in a `pieria transcode` run from a later segment needs before its audio frames
decode as the full run's do, and what it costs. In short: with the encoder started on the full
run's frame grid, on a frame that begins one of its 16-frame batches and numbered as that
frame, a run-in of 512 frames gave the full run's frames byte for byte, so the same decoded
audio, from 794 of 800 stereo starts on; the other 6 were all on noise bursts. 5.1 does less
well: 99 of 160 starts. Seeking an hour in, the first segment's audio came after 1.22 to 1.26 s instead of
12.11 to 12.33 s, nearly all of it decoding the stream from its start.

## Method

**What was run.** A test harness, not committed, feeding synthetic programmes through the
pieces the audio thread uses (`pieria-compress`, `pieria-resample`, `pieria-aac`'s encoder at
the bit rates `transcode` picks: 192 kbit/s for stereo, 384 kbit/s for 5.1). For each
programme it encodes the whole stream (the full run), then for each of 40 starts spread over
it encodes again as a later run does: the encoder starts R frames or a little more before the
start's first frame, on a multiple of 16, numbered as that frame (`Encoder::numbered_from`), and
the resampler starts on one of its FFT blocks. The full run's frames before the start and the
later run's from it are put together, as a player plays segments of the two runs one after
the other, and decoded; so is the full run alone. The difference is taken from the start's
first frame on: its peak to the stream's end, and its RMS over the 3 s after it, both in dB
relative to full scale. A start counts as identical when the later run's frames are the full
run's byte for byte from it on; then the difference is none.

**Programmes**, 120 s each, made in the harness: *bursts*, a tone with a burst of half-scale
noise every 9,000 samples (the tests' signal); *music*, notes of six harmonics every 150 to
600 ms with noise drum hits, in sections 3 s long at −6 and −30 dB; *speech*, low-passed noise
and a 140 Hz voice, syllables at 4 a second, pausing 0.5 s in every 2.5 s; *loud-quiet*,
alternating 1.5 s of near full-scale noise and 1.5 s of a tone 50 dB down. Each at 48 kHz in
stereo; at 44.1 kHz (where frames' shares of the bit rate differ by their number); at 50 kHz,
resampled to 48 kHz; with `--compress` at `acompressor`'s defaults and at Melete's dialogue
settings (`threshold=0.063:ratio=3:attack=10:release=250:makeup=2`); and in 5.1.

**Decoders.** Pieria's AAC decoder throughout; ffmpeg 9.0.2 as a black box (ADTS files
decoded to 32-bit floats) on three starts each of *music*, *speech* and *bursts* at 48 kHz.

**Machine.** arm64, 16 cores; release build; the encoder on one thread.

**Seek time.** A synthetic file made with ffmpeg 9.0.2 (`aevalsrc` tones and noise, 3,700 s of
48 kHz stereo, AC-3 at 384 kbit/s, in Matroska), through `audio::spawn` and its queue as
`transcode` runs them, built for release: the time from the thread's start until the queue
held the 6 s of frames of a segment starting at the time given, three runs each, under other
load (load average 9 to 12).

## Results

Starts identical, starts whose difference passed one 16-bit step (2^-15), and the worst peak
and RMS difference (dBFS) among all, by run-in length in frames (the encoder then starts up to
16 frames earlier, to begin a batch):

| Run-in | Stereo: identical | over a step | peak | RMS | 5.1: identical | over a step | peak | RMS |
|---|---|---|---|---|---|---|---|---|
| 0 | 6 of 800 | 794 | 8.7 | -10.9 | 0 of 160 | 160 | 9.0 | -11.4 |
| 16 | 31 of 800 | 758 | 8.1 | -11.1 | 2 of 160 | 157 | 9.4 | -11.5 |
| 32 | 183 of 800 | 556 | 8.7 | -11.3 | 22 of 160 | 131 | 8.8 | -11.5 |
| 64 | 491 of 800 | 243 | 8.7 | -11.2 | 47 of 160 | 106 | 9.4 | -11.5 |
| 128 | 711 of 800 | 61 | 8.7 | -11.3 | 77 of 160 | 73 | 9.3 | -11.6 |
| 192 | 775 of 800 | 22 | -2.8 | -32.6 | 91 of 160 | 63 | 1.3 | -42.8 |
| 256 | 778 of 800 | 19 | -2.8 | -47.7 | 96 of 160 | 60 | 1.3 | -47.6 |
| 384 | 790 of 800 | 10 | -2.8 | -31.8 | 108 of 160 | 48 | 0.8 | -45.5 |
| 512 | 794 of 800 | 6 | -8.4 | -51.5 | 99 of 160 | 58 | 1.3 | -47.6 |
| 768 | 796 of 800 | 4 | -15.7 | -95.0 | 112 of 160 | 44 | 0.8 | -31.3 |
| 1024 | 798 of 800 | 2 | -15.7 | -52.6 | 114 of 160 | 42 | 0.8 | -31.3 |

A start either came to identical frames or stayed more than a step away: none fell between.
Differences above full scale come from noise: two encodings of the same noise decode to
different noise, more so where a band is sent as noise for the decoder to make up.

At 512 frames, by programme: every start identical at 44.1 kHz, with either compressor
setting, and for *music*, *speech* and *loud-quiet* everywhere in stereo. The 6 stereo starts
that weren't are *bursts*: one at 48 kHz (peak -8.4, RMS -85.9) and five resampled from 50 kHz
(peak -15.7, RMS -51.5). In 5.1, *speech* and *loud-quiet* were identical at all 40 starts,
*bursts* at 11 and *music* at 8.

Against the full run's own coding error (its decoded output against the source, over the same
3 s), the differences of the starts that weren't identical, at 512 frames and 48 kHz: the
stereo *bursts* start at -62.7 dB; 5.1 *bursts*, 29 starts, -28.0 dB at worst and -65.6 dB or
lower for 27 of them; 5.1 *music*, 32 starts, -19.0 dB at worst and -54.3 dB or lower for 30.

**Longer compressor releases.** `--compress` takes releases up to 9 s; both settings above
use 250 ms. With `release=1000` and `release=2000`, 20 starts each of *music* and *loud-quiet*
were all identical at 512 frames. With `release=9000`, *loud-quiet* was too, but no *music*
start was (16 of 20 over a step, peak -20.8, RMS -59.1); at 1,024 frames all 20 were. The
compressor's level falls with a time constant of a quarter of the release, so at 9 s it hasn't
settled within the run-in's 11 s.

**Why the rest don't meet.** The encoder's state is its saved bits, its average entropy and
where its searches start. Traced on a few 5.1 starts, the average came to the full run's
within about 160 frames; the saved bits could stay a byte or more apart over hundreds of
frames that came out the same, and frames then differed again, until at some frame the two
met.

**Without the batch or the numbering.** Started on any frame rather than a batch's first,
12 starts over 30 s of stereo *music* at 48 kHz came to identical frames in 0, 4 and 9 cases at
64, 256 and 1,024 frames, against 6, 12 and 12 on a batch's first. At 44.1 kHz, without
numbering the frames as the full run's, *music* never met (40 starts over 40 s, all differing
to the stream's end); numbered, within 162 frames (150 starts over 120 s). Resampled from
50 kHz with the resampler started on a multiple of the rates' common block (25 samples in, 24
out) rather than on its FFT block, none of 150 starts met.

**ffmpeg as a black box.** The ADTS streams of three starts each of *music*, *speech* and
*bursts* at 48 kHz, at run-ins of 0, 64 and 512 frames, decoded with ffmpeg: the same peaks and
RMS as Pieria's decoder (to 0.1 dB, but -3.9 against -3.3 dBFS for *bursts* at 0, where the
two decoders make up different noise), and none at 512.

**Seek time**, first segment's audio:

| Segment at | Run-in | From the first segment's start (#439) |
|---|---|---|
| 15 s | 0.06 s | 0.07 to 0.08 s |
| 60 s | 0.07 to 0.08 s | 0.22 to 0.23 s |
| 600 s | 0.25 s | 2.05 to 2.07 s |
| 3,600 s | 1.22 to 1.26 s | 12.11 to 12.33 s |

The run-in's own encoding is the 0.06 s at 15 s; what grows with the segment's start is the
decoding from the stream's start, as it did before #439.
