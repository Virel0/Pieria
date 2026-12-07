# HE-AAC decoding against ffmpeg, 2026-12-07

Pieria's `pieria-aac` example `decode FILE` against `ffmpeg -c:a aac -f aac -i FILE -f f32le -`,
both writing interleaved 32-bit float PCM to `/dev/null`, as `docs/decisions/speed-and-memory.md`
asks. ffmpeg ran with `-threads 1` before `-i` and with its default; the two took the same time.
Each command ran 7 times after one run not counted, the three taking turns. The table gives the
median wall and processor times and the largest peak memory, measured as `bench/benchmark.py`'s
`run()` does (`os.wait4`). Only the arm64 desktop was measured.

## Files

Five minutes of pink noise from `anoisesrc` and two tones from `aevalsrc`, the same signal as the
MP3 benchmark's, encoded to ADTS by Apple's `afconvert`. They aren't committed.

```sh
ffmpeg -f lavfi -i "anoisesrc=r=48000:d=300:a=0.1:c=pink:seed=7" \
  -f lavfi -i "aevalsrc=0.3*sin(2*PI*(220+50*sin(t))*t)|0.3*sin(2*PI*330*t)*sin(2*PI*0.5*t):s=48000:d=300" \
  -filter_complex "[0][1]amerge=inputs=2,pan=stereo|c0=c0+c1|c1=c0+c2" -c:a pcm_s16le bench.wav
afconvert -f adts -d aach -b 64000 bench.wav stereo.aac
ffmpeg -i bench.wav -ac 1 -ar 44100 mono.wav
afconvert -f adts -d aach -b 32000 mono.wav mono.aac
```

- Stereo: 48000 Hz out, 24000 Hz core, 64 kbit/s, 7,034 frames, 2.4 MB.
- Mono: 44100 Hz out, 22050 Hz core, 32 kbit/s, 6,463 frames, 1.2 MB, decoded to two channels
  by both.

## Times

Wall time, with processor time in brackets:

| File | Pieria before | Pieria | ffmpeg, one thread | ffmpeg, threads | Peak: Pieria / ffmpeg |
|---|---|---|---|---|---|
| Stereo | 3.07 s (3.08) | 922 ms (924) | 345 ms (474) | 344 ms (473) | 4.5 / 15.5 MiB |
| Mono | 1.42 s (1.42) | 428 ms (430) | 225 ms (343) | 225 ms (344) | 4.1 / 16.1 MiB |
| `at-he-stereo-48k-clicks.aac` | | 4.1 ms (3.2) | 21.0 ms (20.6) | 21.0 ms (20.3) | 2.9 / 15.0 MiB |

"Before" is this change's decoder with the filter banks as they were. On the 5-minute files,
Pieria takes 2.7 and 1.9 times ffmpeg's wall time, and 1.95 and 1.25 times its processor time,
with under a third of its memory. On the test files, ffmpeg's own start-up dominates.
Later: with the banks on FFTs (#144), the 5-minute files decode in 340 ms against ffmpeg's 366
ms (stereo) and 165 ms against 232 ms (mono) (`2026-12-07-he-aac-fft.md`).

## Where the time goes

`sample`, on the stereo file decoded three times over, counting the decoding thread only:

| Stage | Share |
|---|---|
| Synthesis bank | 50 % |
| Analysis bank | 23 % |
| Inverse filtering and copies | 6 % |
| Copying memory | 5 % |
| Envelope adjustment | 3 % |
| The core (spectra, inverse MDCT, TNS) | 8 % |

The banks work out each slot's modulation as plain sums: 64 by 128 terms a slot for synthesis,
32 by 64 for analysis. This change reorders those sums so the compiler turns them into vector
instructions. Each output still adds the same terms in the same order, so the output is the same
to the bit on both files. That took the stereo file from 3.07 s to 922 ms. The rest of the gap is
the sums themselves: a fast Fourier transform does the synthesis modulation in 448 butterflies
a slot instead of 8,192 multiply-adds, and is the next step. No SIMD or `unsafe` code was added.
