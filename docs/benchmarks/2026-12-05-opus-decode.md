# Opus decoding against ffmpeg, 2026-12-05

Pieria's `pieria-opus` example `opus_decode FILE OUT` against `ffmpeg -threads 1 -i FILE -f f32le`,
with ffmpeg's own `opus` decoder and with `-c:a libopus`, all writing interleaved 32-bit float
PCM to `/dev/null`, as `docs/decisions/speed-and-memory.md` asks. The example reads the file,
decodes and writes on three threads, as ffmpeg does.

Each command ran 7 times, the three taking turns; the tables give the median wall time, the
median CPU time (user and system) and the largest peak memory, measured as
`bench/benchmark.py`'s `run()` does: `os.wait4` on the desktop, GNU time on Linux. The desktop
was shared with other jobs during the runs (load average about 12), which slows every command
alike but not by the same amount every run.

## File

Five minutes of stereo at 48 kHz, 128 kbit/s, 5.2 MB of Matroska: a pair of tones on each
channel with pink noise, encoded by ffmpeg's libopus encoder (CELT frames of 20 ms at this
rate). Each machine made its own copy with its own ffmpeg.

```sh
ffmpeg -f lavfi -i "aevalsrc=0.3*sin(2*PI*440*t)+0.1*sin(2*PI*3001*t)|0.3*sin(2*PI*550*t)+0.1*sin(2*PI*5003*t):s=48000:d=300" \
  -f lavfi -i "anoisesrc=c=pink:a=0.1:r=48000:d=300" \
  -filter_complex "[1]aformat=channel_layouts=mono,pan=stereo|c0=c0|c1=c0[n];[0][n]amix=inputs=2:normalize=0" \
  -c:a libopus -b:a 128k long128.mkv
```

## Times

| Machine | Pieria | ffmpeg `opus` | ffmpeg `libopus` | CPU: Pieria / `opus` / `libopus` | Peak: Pieria / `opus` |
|---|---|---|---|---|---|
| arm64 desktop, ffmpeg 9.0.2 | 0.588 s | 0.529 s | 0.565 s | 0.71 / 0.86 / 0.91 s | 7.7 / 15.8 MiB |
| Low-power x86-64 (SSE4.2, no AVX), Linux, ffmpeg 9.1 | 1.51 s | 1.44 s | 1.62 s | 1.69 / 2.12 / 2.29 s | 7.3 / 54.0 MiB |

Pieria built as the project builds Linux binaries: static, `x86_64-unknown-linux-musl`, no
`target-cpu`. Pieria takes 11 % more wall time than ffmpeg's own decoder on the desktop and 5 %
more on the x86-64 machine, and 4 % and 7 % less than ffmpeg with libopus; it uses less CPU time
than either and under half and a seventh of their peak memory. The speed rule asks for at least
ffmpeg's speed: decoding is not there yet against ffmpeg's own decoder. Later: on threads (#125)
it takes 19 % to 42 % less wall time than ffmpeg's own decoder on the desktop and 6 % to 18 %
less on the x86-64 machine (`2026-12-06-opus-decode.md`).

## Where the time goes

From a time profile of the decoding alone on the desktop (490 ms for the file): about a quarter
goes to turning PVQ codeword indices into pulses (4.3.4.2), whose loop is cheap but runs 38
million times for this file (14.5 million dimensions in 1.5 million codewords); about a quarter
to the rest of the bands' shapes (splits, stereo, spreading); a fifth to the inverse MDCT and its
FFT; the rest to the range decoder, the post-filter and de-emphasis.
