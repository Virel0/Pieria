# MP3, AC-3 and DTS to PCM and FLAC against ffmpeg, 2026-12-25

Converting an AVI file's MP3, AC-3 or DTS to PCM, and its MP3 to FLAC, took longer than ffmpeg on
the low-power x86-64 machine (4 cores, SSE4.2, no AVX). The same streams as raw files and in
Matroska were slow too, which is what this covers. What AVI adds is in
`2026-12-25-avi-audio-speed.md`.

## Method

Twenty minutes of 48 kHz stereo, a minute of two rising tones and noise 20 times over:

```sh
ffmpeg -f lavfi -i "aevalsrc='0.4*sin(2*PI*(200+3*t)*t)+0.1*random(0)|0.4*sin(2*PI*(300+2*t)*t)+0.1*random(1)':s=48000:d=60" a.wav
ffmpeg -stream_loop 19 -i a.wav -c:a libmp3lame -b:a 192k r.mp3
ffmpeg -stream_loop 19 -i a.wav -c:a ac3 -b:a 448k r.ac3
ffmpeg -stream_loop 19 -i a.wav -c:a dca -strict -2 -b:a 768k r.dts
```

`pieria pcm FILE --format s16le` and `pieria convert FILE OUT --to flac` against ffmpeg 9.1's
`-c:a pcm_s16le -f s16le` and `-c:a flac`, at each program's default threads, PCM to `/dev/null`.
Pieria was built in release against glibc. Each command ran 6 times, the
commands taking turns, starting only at a load under 1.0. The tables give the median wall time, with
the median processor time in brackets, and the largest peak memory.

## Results

| Job | Before | After | ffmpeg | Peak: after / ffmpeg |
|---|---|---|---|---|
| MP3 to PCM | 2.80 s (2.78) | 1.54 s (2.19) | 1.55 s (2.69) | 9.6 / 55.3 MiB |
| AC-3 to PCM | 2.31 s (2.30) | 1.39 s (2.09) | 1.71 s (2.62) | 9.9 / 53.9 MiB |
| DTS to PCM | 3.73 s (3.71) | 2.41 s (3.07) | 2.82 s (5.67) | 9.4 / 55.3 MiB |
| MP3 to FLAC | 7.24 s (9.03) | 3.22 s (9.33) | 3.92 s (6.37), from Matroska | 16.7 / 61.1 MiB |
| AC-3 to FLAC | 7.22 s (8.49) | 3.25 s (9.17) | 3.77 s (6.24) | 17.1 / 59.4 MiB |
| DTS to FLAC | 7.17 s (10.04) | 3.47 s (10.21) | 4.22 s (9.48) | 15.2 / 61.1 MiB |

From the raw MP3 file ffmpeg's FLAC took 10.20 s (21.08), which wasn't looked into; the table has its
time from Matroska, where Pieria's was 3.23 s before the changes to the MP3 decoder. With
`--threads 1`, FLAC took 8.68 s from MP3 (8.99 before) and 9.94 s from DTS (9.85 before the DTS
decoder's change was in).

The bytes written are the same as before for all three codecs: 16-bit and float PCM, PCM of a
window mixed to mono at 8 kHz with its loudness, and FLAC on four threads.

## Where the time went

- **Stages in turn.** ffmpeg decodes, encodes and writes on threads of their own, even with
  `-threads 1`: held to one core it took 2.65 s for MP3 to PCM and 6.83 s for MP3 to FLAC. `pieria
  pcm` did it all on one thread, and FLAC was encoded on one. `pcm` now decodes ahead, and FLAC's
  frames are encoded on `--threads` threads.
- **MP3's filter bank.** Decoding alone took 0.41 s for `2026-12-05-mp3-decode.md`'s file until
  releases were built with link-time optimization, and 0.46 s since (bisected to that change). The
  cosine transform was then inlined into the filter bank, where the compiler made most of its vector
  arithmetic scalar again. Written on four lanes and kept out of line it is vectors again: 0.42 s.
- **Clearing memory.** The MP3 decoder cleared its work space for each frame, and then wrote all of it;
  without that, and with the powers looked up with their signs, the file takes 0.38 s. The DTS decoder
  cleared 80 KiB of subband samples for each frame, of which a stereo frame of 512 samples uses 4 KiB.
  It now clears the slots the frame before wrote: 2.52 s instead of 2.96 s for the decoder alone.

Tried and left out, as each gained under 3 %: moving long codewords' lookup out of the Huffman loop
(none), and aligning the filter bank's window (1 %).

AC-3 and DTS decoding took what `2026-12-08-ac3-simd.md` and `2026-12-08-dts-simd.md` say, before
these changes.
