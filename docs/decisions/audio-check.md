Decision: Add the local command `pieria audio-check [--start-ms N] [--duration-ms N] FILE [STREAM]`.
It inspects decoded audio and reports timestamps worth listening to. It never changes a file,
rejects a download or assigns a quality score.

## Inspecting a passage

```sh
pieria audio-check --start-ms 90000 --duration-ms 30000 movie.mkv 1
```

The example inspects 90 through 120 seconds of stream index 1, counted from zero across all
streams. Omit the index to choose the first audio stream. Both options are whole milliseconds.
Start defaults to zero and can be up to 24 hours. Duration defaults to six hours and can be
from 1 ms through six hours. Native decoding can require earlier samples for seeking. The
work limit applies to waveform analysis, with a second six-hour sample cap for overlapping
timestamps. Decoding time depends on the file.

The interval uses the file's presentation timestamps. In particular, a transport
stream can start well after timestamp zero. For a short check, inspect
`pieria probe FILE` locally and add the reported start offset in milliseconds
to the desired playback time. A window before the first sample cannot establish
whether the audio is damaged. Avoid sharing raw probe output containing tags.

Use a local regular file on a platform with the CLI’s nonblocking file open (Linux, Android,
macOS, iOS, tvOS or FreeBSD). Only the specified input is opened, including for hybrid WavPack
where the correction file is ignored. The command uses Pieria's built-in decoders, keeps
a short history in memory and writes JSON to standard output. It sends nothing over the
network. The report omits names, paths, tags, fingerprints and samples. As with other file
commands the shell history and process list may show the command line.

## Reading schema 1

The report gives the sample rate, channel count and actual number of samples inspected per
channel. `window_limit_reached` means the decoder reached or passed the end of the interval.
It can be true even if the file ended there. `decoded_frames_with_partial_damage` comes from
the decoder and can include pre-roll. It excludes frames skipped completely.

In `evidence.findings`, `start_ms` and exclusive `end_ms` are rounded outwards on the original
timeline. `channel` is zero-based in decoder order, or null for clock findings. The first
128 findings of each kind are listed, sorted by start time, and `evidence.omitted` counts the
further ones by kind. The limit is for each kind so that a loud master's peaks can't hide a
single mute. For a busy track, narrow the time range to review later passages.

- `near_full_scale` flags at least four adjacent samples on the same side at magnitude
  0.99996 or above. Check for clipping. Mastering and floating-point headroom matter.
- `dropout` flags 2 to 200 ms at or below magnitude 0.0001 with samples of magnitude 0.05
  or greater within 5 ms on each side. The margin allows for smearing by lossy compression.
  Abrupt edits can produce these cuts.
- `jump` flags an isolated step of at least 0.4 with four small differences on each side
  (at most 0.02, allowing an immediate return). Percussion may produce ticks.
- `repeated_audio` looks for a loop at distances of 256, 512, 960, 1024, 1152, 1536
  or 2048 decoded samples. The interval marks the initial evidence for a loop. Matching
  in groups of 64 allows an unaligned start. It takes about three exact repetitions
  or four close repetitions after lossy encoding. For close matches, squared error
  must stay within 15% of the average energy of each compared pair of groups,
  and within 3% across three periods in a row, so a loop that starts roughly is reported
  once it settles. The detector filters quiet material, constant levels
  and simple tones, including pairs of steady tones. Musical loops can still match.
  Resampling can shift the period outside the supported distances.
- `timeline_gap` and `timeline_overlap` flag changes over 3 ms in the decoder's sample
  positions and reset channel histories. Small differences may come from rounding.
  Some decoders count samples continuously. Matroska decoding from the beginning does
  this even across a missing packet interval. A later indexed seek can reveal the gap.
  Packets missing from a transport stream aren't reported as a gap, even after a seek.
  Treat timestamps after a hidden gap as approximate.

The analysis requires a stable layout of 1 to 8 channels at 8 to 192 kHz and finite samples.
An empty interval, unsupported stream or failed decode returns an error without a report.

Why: A brief electronic tick or stutter in a long soundtrack is hard to find by ear. A short
list of reproducible observations helps a listener check the same passage in different
players. Intended effects and edits can trigger every detector. Lossy artifacts, glitches
introduced by playback hardware and defects outside these rules can go undetected. A clean
report means only that the checks did not trigger in the inspected samples.

Date: 2026-12-21
