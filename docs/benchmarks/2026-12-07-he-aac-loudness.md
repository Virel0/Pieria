# Loudness of HE-AAC against Melete's ffmpeg run, 2026-12-07

`pieria loudness FILE` against the run Melete makes for ReplayGain at import, as in
`2026-12-05-loudness.md`:

```sh
ffmpeg -hide_banner -nostats -v info -nostdin -i file:FILE -vn -map 0:a:0 \
  -af loudnorm=print_format=json -f null -
```

Timed with `bench/benchmark.py --jobs loudness --runs 7`: the median wall time and CPU time
(user and system) of the last six runs, and the largest peak memory, from `os.wait4`. Only the
arm64 desktop was measured, with ffmpeg 9.0.2 and Pieria built natively.

## Files

The five-minute files of `2026-12-07-he-aac-decode.md`, made by Apple's `afconvert`: stereo at
48000 Hz and 64 kbit/s, and mono at 44100 Hz and 32 kbit/s, as ADTS. The stereo one was also
written by `afconvert` to MP4, with its `iTunSMPB` note, and copied with
`ffmpeg -c copy -bitexact` into Matroska. None is committed.

## Times

Wall time, with CPU time in brackets; peak memory in MiB.

| File | Pieria | ffmpeg | Peak: Pieria / ffmpeg |
|---|---|---|---|
| Stereo, ADTS | 0.92 s (1.35) | 8.18 s (8.60) | 5.1 / 68.4 |
| Stereo, MP4 (Apple's) | 0.92 s (1.35) | 8.16 s (8.57) | 5.3 / 68.6 |
| Stereo, Matroska | 0.92 s (1.36) | 7.97 s (8.36) | 5.2 / 69.0 |
| Mono, ADTS | 0.44 s (0.86) | 8.16 s (8.45) | 6.8 / 67.8 |

Pieria takes about a ninth of ffmpeg's wall time on the stereo files and an eighteenth on the mono
one, and under a tenth of its memory. Almost all of ffmpeg's time is `loudnorm`'s analysis,
not decoding: decoding alone, Pieria was still 2.7 times slower than ffmpeg on the stereo file
(`2026-12-07-he-aac-decode.md`), in SBR's filter banks. Later: with the banks on FFTs (#144),
decoding is faster than ffmpeg's and this job took 445 ms on the stereo file
(`2026-12-07-he-aac-fft.md`).

## Output

The samples per channel equal ffmpeg's on every file: 14,405,632 for the ADTS and Matroska
stereo, 14,400,000 for Apple's MP4 (its note's priming and padding dropped) and 13,236,224 for
the mono file. Integrated loudness is within 0.006 LU of ffmpeg's `ebur128` filter on all four.
True peak is 0.06 to 0.08 dB higher than ffmpeg's.

## Not measured

ffmpeg's own MP4 copy of the 5-minute ADTS file gets a version 1 movie header (its 64-bit
duration at ffmpeg's ADTS time scale of 28,224,000 Hz), which `pieria-mp4` refuses as it refuses
every such header, so that file was left out.
