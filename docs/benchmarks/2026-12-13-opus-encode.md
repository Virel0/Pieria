# Converting to Opus against ffmpeg, 2026-12-13

`pieria convert FILE OUT --to opus --bitrate 160` against Melete's command, `ffmpeg -nostdin
-loglevel error -y -i FILE -map 0:a:0 -map_metadata 0 -vn -c:a libopus -b:a 160k -f ogg OUT`,
each at its default threads and with one (`--threads 1`, `-threads 1`), as
`docs/decisions/speed-and-memory.md` asks. Each command ran 8 times; the first run isn't counted.
The tables give the median wall time and CPU time (user and system) and the largest peak memory:
`os.wait4` on the desktop, GNU time on Linux. Pieria was built as the project builds Linux
binaries: static, `x86_64-unknown-linux-musl`, no `target-cpu`.

## Files

Five minutes of stereo, 16-bit FLAC: ten 8-second synthetic signals (a music-like mix, a piano, a
pad of strings, a sung line, plucked guitar, a drum kit, a mix of those, an organ, a choir and
speech-like syllables) one after another, looped, at 48 kHz, and the same resampled to 44.1 kHz
by ffmpeg, which Pieria resamples back to 48 kHz as ffmpeg does for libopus.

## Results

Wall time, with CPU time in brackets, in seconds; peak memory in MiB.

arm64 desktop (shared with other jobs, load average about 25), ffmpeg 9.0.2, libopus 1.6.1:

| File | Threads | Pieria | ffmpeg | Peak: Pieria / ffmpeg |
|---|---|---|---|---|
| 44.1 kHz | default | 1.57 (1.70) | 2.46 (3.08) | 14.6 / 18.4 |
| 44.1 kHz | one | 1.65 (1.65) | 2.45 (3.00) | 6.0 / 17.3 |
| 48 kHz | default | 1.31 (1.44) | 2.45 (2.91) | 13.7 / 18.0 |
| 48 kHz | one | 1.45 (1.44) | 2.45 (2.88) | 5.5 / 17.0 |

Low-power x86-64 machine, 4 cores, Linux, ffmpeg 9.1, libopus 1.6.1:

| File | Threads | Pieria | ffmpeg | Peak: Pieria / ffmpeg |
|---|---|---|---|---|
| 44.1 kHz | default | 4.24 (4.61) | 5.04 (6.00) | 17.8 / 56.1 |
| 44.1 kHz | one | 4.46 (4.42) | 5.06 (6.00) | 7.4 / 55.8 |
| 48 kHz | default | 3.48 (3.89) | 5.00 (5.68) | 17.1 / 55.8 |
| 48 kHz | one | 3.73 (3.70) | 5.05 (5.73) | 6.4 / 55.5 |

On the desktop, a 33-second stereo recording looped to 5 minutes gave the same picture: 1.53 s
against 2.31 at 44.1 kHz and 1.31 against 2.27 at 48 kHz.

## Where the time goes

Before two changes, the encoder alone took 2.5 s of CPU for 5 minutes on the desktop and the
conversion lost to ffmpeg in wall time, ffmpeg running its decoding and encoding side by side:
the pre-filter's pitch search (half the time) summed its correlations one product at a time, and
the pulse search a quarter. Summing in eight lanes, which vectorizes, and scoring eight pulse
places at a time, brought the encoder to 1.3 s. The analysis isn't normative, so the order of
the sums is free; the measures in `docs/decisions/opus-encoder.md` didn't move.
