Decision: `pieria-loudness` measures loudness by ITU-R BS.1770-4 and EBU R 128 through the
`ebur128` crate, version 0.1.11, pinned: the K-weighting, the 400 ms blocks and their gates,
the loudness of each 100 ms, the sample peak and the true peak (oversampled four times below
96 kHz, twice below 192 kHz). Integrated loudness is the crate's, from every block's exact
energy. The loudness range isn't: Pieria takes the short-term loudness every 100 ms from the
first full 3 s on, as the mean energy of the last 30 steps of 100 ms (summing 3 s of samples
every 100 ms, as the crate's own short-term loudness does, took 40 % of the time), and works
the range out itself, by EBU Tech 3342 with the two
choices ffmpeg's `ebur128` filter makes (values kept to 0.01 LU, rounded down; each percentile
at rank ⌈p × (n − 1)⌉ − 1), as `docs/observations/loudness-range.md` records. Channels weigh as
that filter weighs them: front channels and mono 1, every side, back and back-centre channel
1.41, the LFE channel nothing, though its peaks count. A meter is fed Pieria's planar blocks,
integer or float; a float sample that isn't finite, or is 96 dB or more over full scale
(2^16), is refused: no file holds such audio, and the true-peak filter's `f32`s would
overflow. Its memory is bounded by the limits: the 400 ms of filtered audio it keeps (3.2 bytes per
channel and sample per second) by `max_allocation`, the 8 bytes kept per 100 ms by `max_elements` (over
nine days of audio by default), and the range's bins take a fixed 68 KB. ReplayGain 2.0's gain is −18 LUFS less the
integrated loudness, its peak the true peak as a fraction of full scale, as Melete writes
them; an album is measured as its tracks played one after another.

`measure_file` measures a file's audio stream as `pieria-audio` decodes it, each channel by the
speaker it feeds: LFE channels left out; back, side and top back channels at 1.41; front, wide,
top front and unnamed ones at 1. A stream that names no speakers counts as ffmpeg's default
layout for its channel count (3 as 2.1, 4 as 4.0, 5 as 5.0, 6 as 5.1, 7 as 6.1, 8 as 7.1;
`docs/observations/audio-decoding.md`). The values follow ffmpeg's `ebur128` filter, not the
`loudnorm` filter Melete runs today, where the two differ.

`ebur128` was vetted before use. Licence: MIT, a port of libebur128 (MIT) with both copyrights
in its licence; it pulls in `bitflags` 1.3.2, `dasp_frame` and `dasp_sample` 0.11 and
`smallvec` 1.16.6, all MIT or Apache-2.0. Upkeep: one maintainer, releases from 2020 to
2026-10-26, issues answered within weeks. No telemetry, and no file, network, environment or
process access in it or its dependencies. Its build script compiles C only for its own
comparison tests, behind a feature Pieria leaves off. `unsafe`: outside its tests and its C
API (also off), five uses: setting and restoring the x86 flush-to-zero flag around filtering,
and unchecked indexing of the true-peak filter's ring buffer, whose position stays within it
by construction. It was fuzzed through Pieria's meter (the `loudness` target) before use, which
found one panic: at 16 and 17 Hz, the 400 ms of audio it keeps rounds to fewer samples than its
first block needs. The meter takes rates from 18 Hz, where no other rate has that gap.

Why: The crate passes EBU Tech 3341's loudness and true-peak tests and Tech 3342's range tests,
and its values agree with ffmpeg's filter, Melete's reference, within 0.01 LU on integrated
loudness. Its own loudness range samples the short-term loudness once a second, where Tech 3342
(2023) asks for ten times a second, and differs from ffmpeg's by up to 1.9 LU on programme
whose loudness changes slowly; the 100 ms steps and ffmpeg's two choices bring it to ffmpeg's
value exactly on every signal tried, and a range kept in fixed bins costs the same however long
the audio. Exact block energies, rather than the crate's histogram mode, keep integrated
loudness within 0.01 LU of ffmpeg where the histogram drifted 0.05 LU. The crate's true peak is
kept although, on content with energy near the top of the band at 44.1 and 48 kHz, it reads up
to 0.18 dB under ffmpeg's, itself under the band-limited peak: a flatter oversampling filter
would be Pieria's own code and cost time, for a value Melete uses only to keep ReplayGain from
clipping and trailers under −2 dBTP. `loudnorm` measures after resampling to 192 kHz and leaves
out 7.1's last two channels whatever they are; on music-like audio it agrees with `ebur128`
within 0.1 LU, but it reads up to 0.2 LU lower on audio with energy near the top of the band or
at low rates and over 1 LU lower on 7.1, so BS.1770 as `ebur128` applies it is the reference.

Date: 2026-12-05
