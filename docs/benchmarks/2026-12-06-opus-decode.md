# Opus decoding against ffmpeg, 2026-12-06

Pieria's `pieria-opus` example `opus_decode FILE OUT` against `ffmpeg -threads 1 -i FILE -f f32le`,
with ffmpeg's own `opus` decoder and with `-c:a libopus`, all writing interleaved 32-bit float
PCM to `/dev/null`, as `docs/decisions/speed-and-memory.md` asks. "main" is the example and
decoder before this change, "new" after it. The new example reads the file through the
container reader rather than whole, decodes through `StreamDecoder::decode_threaded` with the
default threads (4 on both machines), and writes on a thread of its own; packets and decoded
blocks go between threads 32 at a time.

Each command ran 8 times, the four taking turns, and the first run of each is not counted. The
tables give the median wall time and CPU time (user and system), measured with `os.wait4`, and
the largest peak memory: `os.wait4` on the desktop, GNU time on Linux (3 runs), since a forked
Python's own memory counts in `os.wait4` there. Pieria built as the project builds Linux
binaries: static, `x86_64-unknown-linux-musl`, no `target-cpu`.

## Files

Five minutes each at 48 kHz, encoded by ffmpeg's libopus encoder (all CELT, 20 ms frames): a
chord with vibrato and a beat, a decaying tone every half second, and pink noise. Each machine
made its own copy with its own ffmpeg.

```sh
src='-f lavfi -i aevalsrc=0.2*sin(2*PI*(220+3*sin(6*t))*t)*(0.6+0.4*sin(2*PI*2*t))+0.12*sin(2*PI*277.2*t)+0.1*sin(2*PI*329.6*t)+0.05*sin(2*PI*1760*t)*exp(-8*mod(t\,0.5))|0.2*sin(2*PI*(330+3*sin(5*t))*t)*(0.6+0.4*cos(2*PI*2*t))+0.12*sin(2*PI*440*t)+0.08*sin(2*PI*659*t)+0.05*sin(2*PI*2637*t)*exp(-8*mod(t+0.25\,0.5)):s=48000:d=300 -f lavfi -i anoisesrc=c=pink:a=0.06:r=48000:d=300:seed=3'
mix='[1]aformat=channel_layouts=mono,pan=stereo|c0=c0|c1=0.7*c0[n];[0][n]amix=inputs=2:normalize=0'
ffmpeg $src -filter_complex "$mix" -c:a libopus -b:a 128k s128.mkv   # and 64k, 256k
ffmpeg $src -filter_complex "$mix,pan=mono|c0=0.5*c0+0.5*c1" -c:a libopus -b:a 48k m48.mkv
ffmpeg $src -filter_complex "$mix,pan=5.1|FL=c0|FR=c1|FC=0.5*c0+0.5*c1|LFE=0.3*c0|BL=0.6*c1|BR=0.6*c0" \
  -c:a libopus -b:a 256k c51.mkv
```

The 5.1 file has four streams, two of them stereo.

## Decoding

Wall time, with CPU time in brackets, in seconds; peak memory in MiB.

arm64 desktop, ffmpeg 9.0.2:

| File | main | new | ffmpeg `opus` | ffmpeg `libopus` | Peak: new / `opus` |
|---|---|---|---|---|---|
| Mono 48 kbit/s | 0.313 (0.414) | 0.189 (0.201) | 0.325 (0.594) | 0.371 (0.638) | 3.2 / 15.7 |
| Stereo 64 kbit/s | 0.506 (0.614) | 0.300 (0.319) | 0.473 (0.789) | 0.573 (0.861) | 4.2 / 15.8 |
| Stereo 128 kbit/s | 0.588 (0.696) | 0.369 (0.388) | 0.528 (0.803) | 0.578 (0.848) | 4.0 / 15.9 |
| Stereo 256 kbit/s | 0.749 (0.856) | 0.533 (0.554) | 0.659 (0.941) | 0.720 (0.991) | 3.6 / 15.7 |
| 5.1, 256 kbit/s | 1.521 (1.658) | 0.348 (1.232) | 1.446 (1.740) | 1.531 (1.825) | 7.3 / 16.6 |

Low-power x86-64 (4 cores, SSE4.2, no AVX), Linux, ffmpeg 9.1:

| File | main | new | ffmpeg `opus` | ffmpeg `libopus` | Peak: new / `opus` |
|---|---|---|---|---|---|
| Mono 48 kbit/s | 0.750 (0.840) | 0.522 (0.561) | 0.640 (0.983) | 0.795 (1.123) | 1.9 / 53.7 |
| Stereo 64 kbit/s | 1.177 (1.292) | 0.808 (0.872) | 0.958 (1.319) | 1.208 (1.577) | 2.2 / 54.3 |
| Stereo 128 kbit/s | 1.362 (1.479) | 0.985 (1.047) | 1.117 (1.482) | 1.365 (1.736) | 2.3 / 54.3 |
| Stereo 256 kbit/s | 1.732 (1.851) | 1.314 (1.379) | 1.397 (1.766) | 1.632 (2.006) | 2.3 / 54.5 |
| 5.1, 256 kbit/s | 4.348 (4.628) | 1.001 (3.520) | 3.047 (3.531) | 4.220 (4.694) | 5.7 / 55.0 |

The new decoder takes 29 % to 41 % less wall time than main on the desktop and 24 % to 31 %
less on the x86-64 machine for mono and stereo, and 77 % less for 5.1 on both, whose streams
decode on four threads. Against ffmpeg's own decoder it takes 19 % to 42 % less wall time on the
desktop and 6 % to 18 % less on the x86-64 machine for mono and stereo, the least at 256 kbit/s
there; 76 % and 67 % less for 5.1. CPU time is below ffmpeg's for every file but the x86-64 5.1
file, where it is the same, and peak memory is under half of ffmpeg's.

## Loudness

ffmpeg's run for ReplayGain (`-af loudnorm=print_format=json -f null -`, as in
`2026-12-05-loudness.md`) against a harness that isn't part of the change: `decode_threaded`
feeding `pieria_loudness::Meter` (`pieria loudness` doesn't take Opus yet, as `pieria-audio`
doesn't decode it). 3 runs after one; median wall (CPU) in seconds, and peak memory in MiB,
the largest of the runs on the desktop and from one run under GNU time on the x86-64 machine:

| Machine, file | Pieria | ffmpeg | Peak: Pieria / ffmpeg |
|---|---|---|---|
| arm64, stereo 128 kbit/s | 0.839 (0.841) | 8.270 (8.897) | 8.1 / 67.6 |
| arm64, 5.1 | 1.230 (2.409) | 21.417 (22.997) | 15.1 / 170.8 |
| x86-64, stereo 128 kbit/s | 2.016 (2.019) | 12.739 (14.453) | 6.9 / 94.4 |
| x86-64, 5.1 | 3.098 (6.328) | 55.361 (58.985) | 13.3 / 184.9 |

The harness read the whole file into memory, so its peaks include the file. Integrated loudness
agreed within 0.03 LU and true peak within 0.01 dB of ffmpeg's.

## Output

Against main on these five files the samples differ by at most 1.8e-7, from the FFT's new
order of operations; on the 12 RFC 8251 test vectors at 16 bits, by at most one step on up to
597 samples of a vector, none on the SILK vectors (02 to 04). Every vector still passes RFC
6716's quality measure in stereo and mono at the same scores, and every packet's final range
matches the encoder's.

## Where the time goes

Before the change, on one thread, the PVQ walk from codeword index to pulses took about a
quarter of the decoding on the desktop, and the inverse MDCT a fifth there and a third on the
x86-64 machine. The example also woke a thread for every packet it handed over, which cost
about 90 ms of the 0.588 s on the desktop's 128 kbit/s file. After it, the bands' shapes
(range decoding, PVQ, splitting, folding and spreading) are about two thirds of the decoding
and the inverse MDCT about a sixth on both machines.
