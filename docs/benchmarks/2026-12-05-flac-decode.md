# FLAC decoding against ffmpeg, 2026-12-05

Pieria's `pieria-flac` example `decode FILE` against `ffmpeg -i FILE -f s32le -`, both writing
the same interleaved 32-bit PCM to `/dev/null`, as `docs/decisions/speed-and-memory.md` asks.
"main" is the decoder before this change, "new" after it. ffmpeg ran twice: with `-threads 1`
before `-i`, decoding on one core as Pieria does, and with its default, which decodes several
frames at once on as many cores as it finds.

Each command ran 7 times per file, the four commands taking turns, and the tables give the
median wall time and the largest peak memory. Wall time and peak memory are measured as
`bench/benchmark.py`'s `run()` does: `os.wait4` on the desktop, GNU time on Linux. The outputs of
the new decoder and ffmpeg were compared byte for byte on every file: identical.

## Files

Synthetic audio from ffmpeg's `aevalsrc` (two tones per channel) mixed with `anoisesrc` pink
noise, stereo, each encoded twice: by ffmpeg at `-compression_level 8`, which writes blocks of
1024 samples and linear predictors of order 4 to 12 here, and by libFLAC 1.5.0's `flac -8`
from the same audio, which writes blocks of 4096 samples, orders up to 12 and stereo
decorrelation.

| File | Audio | Encoder | Size |
|---|---|---|---|
| `cd` | 5 min, 44.1 kHz, 16-bit | ffmpeg | 38.9 MB |
| `cd-lib` | the same | libFLAC | 38.2 MB |
| `hires` | 2 min, 96 kHz, 24-bit | ffmpeg | 56.6 MB |
| `hires-lib` | the same | libFLAC | 55.9 MB |

```sh
ffmpeg -f lavfi -i "aevalsrc=0.3*sin(2*PI*440*t)+0.2*sin(2*PI*1234.5*t)|0.25*sin(2*PI*660*t)+0.2*sin(2*PI*97*t):s=44100:d=300" \
  -f lavfi -i "anoisesrc=c=pink:a=0.15:r=44100:d=300" \
  -filter_complex "[1]asplit[n1][n2];[n2]adelay=7[n2d];[n1][n2d]amerge[n];[0][n]amix=inputs=2:normalize=0" \
  -ac 2 -sample_fmt s16 -c:a flac -compression_level 8 cd.flac
# hires: s=96000, d=120, -sample_fmt s32 -bits_per_raw_sample 24
# *-lib: ffmpeg -i X.flac [-c:a pcm_s24le] X.wav && flac -8 X.wav -o X-lib.flac
```

## arm64 desktop, ffmpeg 9.0.2

| File | main | new | ffmpeg, one thread | ffmpeg, threads | Peak: new / ffmpeg |
|---|---|---|---|---|---|
| cd | 127.0 ms | 90.4 ms | 303.7 ms | 153.2 ms | 3.9 / 15.9 MiB |
| cd-lib | 132.4 ms | 88.5 ms | 278.9 ms | 77.7 ms | 4.0 / 17.3 MiB |
| hires | 104.1 ms | 87.2 ms | 272.0 ms | 139.2 ms | 3.9 / 15.7 MiB |
| hires-lib | 121.0 ms | 90.6 ms | 244.1 ms | 68.3 ms | 4.0 / 17.2 MiB |

Other programs were running on this machine, so its times vary by a few percent from run to
run.

## Low-power x86-64, Linux, ffmpeg 9.1 (distribution build)

Four cores with SSE4.2, PCLMULQDQ and no AVX. Pieria built as the project builds Linux
binaries: static, `x86_64-unknown-linux-musl`, no `target-cpu`.

| File | main | new | ffmpeg, one thread | ffmpeg, threads | Peak: new / ffmpeg |
|---|---|---|---|---|---|
| cd | 336.7 ms | 304.3 ms | 502.7 ms | 361.3 ms | 2.9 / 53.9 MiB |
| cd-lib | 424.2 ms | 337.6 ms | 530.6 ms | 275.1 ms | 3.1 / 54.3 MiB |
| hires | 327.2 ms | 325.1 ms | 437.4 ms | 318.7 ms | 2.9 / 54.0 MiB |
| hires-lib | 431.4 ms | 319.8 ms | 442.8 ms | 240.4 ms | 3.0 / 54.1 MiB |

## Where the time goes

Timed by stage on `cd-lib` with builds that wrap each stage in a clock (not part of the change),
median of three runs. Before the change, residuals were decoded and predicted subframe by
subframe, so its first row times the Rice codes alone; after it, the whole reading of each
subframe.

| Stage | aarch64, main | aarch64, new | x86-64, main | x86-64, new |
|---|---|---|---|---|
| Reading subframes, mostly Rice codes | 54 ms | 49 ms | 153 ms | 155 ms |
| Prediction | 56 ms | 27 ms | 135 ms | 135 ms |
| Frame CRC | 10 ms | 2 ms | 20 ms | 7 ms |
| Stereo | 7 ms | 2 ms | 59 ms | 10 ms |

On `hires-lib`, prediction went from 59 to 47 ms on aarch64 and from 164 to 141 ms on x86-64,
where its 64-bit sums now run on the vector units in 32-bit halves. The `decode` example also
interleaves stereo a pair of samples at a time now, rather than one channel at a time with a
stride; the interleaving takes 1 to 7 ms of the times above.

- **Rice codes** are the largest part on x86-64, 5.8 ns a code: each code waits on the one
  before for its place in the stream. Variants tried (a sentinel bit for the leading-zero
  count, one shift less per code, a table for the count, the slow path out of line) gained
  nothing or lost time on one of the two machines; one that drops a check the parameter makes
  needless (`SHORT_RICE`) is kept.
- **Prediction** on aarch64 waits on each sample's multiply-add, shift and add; working out two
  channels side by side halved it where the sums fit 32 bits. With 64-bit sums, or on x86-64,
  where the arithmetic around the wait is the limit, the pairing gained nothing or lost time, so
  it isn't used there. On x86-64, cutting 16-bit samples to 16-bit lanes for the far sums made
  no difference to `cd-lib`, but it costs nothing and the split form it shares gains on
  24-bit audio.
- **Against ffmpeg with threads**, on libFLAC's files, Pieria is still slower: ffmpeg decodes
  several 4096-sample frames at once on separate cores, using 2.3 to 2.4 times its wall time in
  processor time on the x86-64 machine (0.69 s for 0.29 s on `cd-lib`), about what it uses on
  one thread. On ffmpeg's own files, with frames a quarter as long, its threads gain less, and
  Pieria is faster than it on both machines but for `hires` on x86-64, 2 % slower.

## On several threads

`each_block_threaded` (`docs/decisions/threads.md`) through the same example, `decode FILE`,
on its default of 4 decoding threads on both machines, against `threads 1`, which is
`each_block` as above, and ffmpeg as above. Each command ran 7 times, the four taking turns; the
tables give the median wall time, the median processor time (user and system), and the largest
peak memory. The output of every command was the same, byte for byte, on every file.

### Low-power x86-64, Linux, ffmpeg 9.1

| File | One thread | Threads | ffmpeg, one thread | ffmpeg, threads | Peak: threads / ffmpeg |
|---|---|---|---|---|---|
| cd | 303.9 ms (303 CPU) | 126.5 ms (417 CPU) | 502.8 ms (855 CPU) | 370.9 ms (908 CPU) | 6.7 / 54.1 MiB |
| cd-lib | 337.3 ms (336 CPU) | 134.2 ms (444 CPU) | 530.6 ms (678 CPU) | 294.4 ms (704 CPU) | 7.1 / 54.5 MiB |
| hires | 325.0 ms (324 CPU) | 149.2 ms (461 CPU) | 437.2 ms (743 CPU) | 315.5 ms (800 CPU) | 6.2 / 53.7 MiB |
| hires-lib | 319.6 ms (318 CPU) | 148.9 ms (456 CPU) | 442.4 ms (583 CPU) | 258.8 ms (605 CPU) | 6.6 / 54.4 MiB |

### arm64 desktop, ffmpeg 9.0.2

Other programs were running, as above.

| File | One thread | Threads | ffmpeg, one thread | ffmpeg, threads | Peak: threads / ffmpeg |
|---|---|---|---|---|---|
| cd | 94.6 ms (93 CPU) | 26.1 ms (122 CPU) | 310.0 ms (577 CPU) | 162.7 ms (801 CPU) | 7.8 / 15.9 MiB |
| cd-lib | 93.9 ms (92 CPU) | 26.4 ms (119 CPU) | 279.7 ms (377 CPU) | 73.1 ms (441 CPU) | 8.0 / 17.3 MiB |
| hires | 87.8 ms (86 CPU) | 36.6 ms (139 CPU) | 270.7 ms (507 CPU) | 141.0 ms (688 CPU) | 6.9 / 15.8 MiB |
| hires-lib | 97.0 ms (96 CPU) | 34.2 ms (135 CPU) | 239.2 ms (332 CPU) | 70.0 ms (394 CPU) | 7.8 / 17.7 MiB |

- With threads, Pieria takes less wall time than ffmpeg with its threads on every file on both
  machines: on libFLAC's 4096-sample files, where ffmpeg's threads gained most, 134.2 against
  294.4 ms on the x86-64 machine and 26.4 against 73.1 ms on the desktop for `cd-lib`. It also
  uses less processor time than ffmpeg on every file, and under half its peak memory.
- Against one thread, threads take 53 to 72 % less wall time, for 29 to 62 % more processor
  time: the reading thread reads and checks every frame's CRC-16 once more, the calling thread
  reads the file again, and frames are handed between threads. Peak memory rises by 3 to 4 MiB,
  for the frames in flight.
