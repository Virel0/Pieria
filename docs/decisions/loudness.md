Decision: `pieria-loudness` measures loudness by ITU-R BS.1770-4 and EBU R 128 through the
`ebur128` crate, version 0.1.11, pinned: the K-weighting, the 400 ms blocks and their gates, the
loudness of each 100 ms and the sample peak. Integrated loudness is the crate's, from every
block's exact energy. The loudness range isn't: Pieria takes the short-term loudness every 100
ms from the first full 3 s on, as the mean energy of the last 30 steps of 100 ms (summing 3 s of
samples every 100 ms, as the crate's own short-term loudness does, took 40 % of the time), and
works the range out itself, by EBU Tech 3342 with the two choices ffmpeg's `ebur128` filter
makes (values kept to 0.01 LU, rounded down; each percentile at rank ⌈p × (n − 1)⌉ − 1), as
`docs/observations/loudness-range.md` records. Channels weigh as that filter weighs them: front
channels and mono 1, every side, back and back-centre channel 1.41, the LFE channel nothing,
though its peaks count. A meter is fed Pieria's planar blocks, integer or float; a float sample
that isn't finite, or is 96 dB or more over full scale (2^16), is refused: no file holds such
audio, and the true-peak filter's `f32`s would overflow. Its memory is bounded by the limits:
the 400 ms of filtered audio it keeps (3.2 bytes per channel and sample per second) by
`max_allocation`, the 8 bytes kept per 100 ms by `max_elements` (over nine days of audio by
default), and the range's bins take a fixed 68 KB. ReplayGain 2.0's gain is −18 LUFS less the
integrated loudness, its peak the true peak as a fraction of full scale, as Melete writes them;
an album is measured as its tracks played one after another.

The true peak is Pieria's own, by BS.1770-5's Annex 2 (oversample, filter, take absolute
values, keep the largest) with longer filters than the annex's 48-tap example, as its
recommends 5 allows for "a method that gives similar or superior results". A 128-tap
Kaiser-windowed sinc (β 4) puts a value halfway between every two samples. That doubled stream
holds nothing above half its Nyquist frequency, so 8-tap windowed sincs (β 6) take it on to
192 kHz or more: four times the rate at 48 kHz, six at 44.1 kHz, up to 32 below 6 kHz, and
twice from 96 kHz up. A parabola through the largest value on that grid and its two neighbours
gives the top between them. The samples themselves are on the grid, so the true peak never
reads below the sample peak, and the audio after the last sample counts as silence, which the
filters ring into. Its memory is fixed: about 560 bytes per channel and under 80 KB of scratch.

`measure_file` measures a file's audio stream as `pieria-audio` decodes it, each channel by the
speaker it feeds: LFE channels left out; back, side and top back channels at 1.41; front, wide,
top front and unnamed ones at 1. A stream that names no speakers counts as ffmpeg's default
layout for its channel count (3 as 2.1, 4 as 4.0, 5 as 5.0, 6 as 5.1, 7 as 6.1, 8 as 7.1;
`docs/observations/audio-decoding.md`), save Opus of mapping family 255, whose channels have no
speakers and count at 1 each, as ffmpeg's `ebur128` filter weighs them after its `opus` decoder
(`docs/observations/opus-in-containers.md`); `pieria-audio` hands out the codec before the first
block, so the meter is made with the right weights. The values follow ffmpeg's `ebur128` filter,
not the `loudnorm` filter Melete runs today, where the two differ.

`ebur128` was vetted before use. Licence: MIT, a port of libebur128 (MIT) with both copyrights
in its licence; it pulls in `bitflags` 1.3.2, `dasp_frame` and `dasp_sample` 0.11 and `smallvec`
1.16.6, all MIT or Apache-2.0. Upkeep: one maintainer, releases from 2020 to 2026-10-26, issues
answered within weeks. No telemetry, and no file, network, environment or process access in it
or its dependencies. Its build script compiles C only for its own comparison tests, behind a
feature Pieria leaves off. `unsafe`: outside its tests and its C API (also off), five uses:
setting and restoring the x86 flush-to-zero flag around filtering, and unchecked indexing of the
true-peak filter's ring buffer, whose position stays within it by construction (Pieria no longer
turns that filter on). It was fuzzed through Pieria's meter (the `loudness` target) before use,
which found one panic: at 16 and 17 Hz, the 400 ms of audio it keeps rounds to fewer samples
than its first block needs. The meter takes rates from 18 Hz, where no other rate has that gap.

Why: The crate passes EBU Tech 3341's loudness and true-peak tests and Tech 3342's range tests,
and its values agree with ffmpeg's filter, Melete's reference, within 0.01 LU on integrated
loudness. Its own loudness range samples the short-term loudness once a second, where Tech 3342
(2023) asks for ten times a second, and differs from ffmpeg's by up to 1.9 LU on programme
whose loudness changes slowly; the 100 ms steps and ffmpeg's two choices bring it to ffmpeg's
value exactly on every signal tried, and a range kept in fixed bins costs the same however long
the audio. Exact block energies, rather than the crate's histogram mode, keep integrated
loudness within 0.01 LU of ffmpeg where the histogram drifted 0.05 LU.

A true peak that reads low lets ReplayGain clip bright masters, and the crate's read low: the
highest peaks between samples come from the top of the band, which its short filter drops.
Against the band-limited peak of 84 test signals, worked out by FFT at 32 times their rate
(`docs/benchmarks/2026-12-05-true-peak.md`), the crate read up to 2.05 dB low below 192 kHz:
0.95 to 1.87 dB on full-band noise, 1.35 to 2.05 dB on clipped mixes. ffmpeg's `ebur128` read up
to 1.38 dB low, the annex's example filter, run as a model, up to 1.70 dB. At 192 kHz neither
the crate nor ffmpeg oversamples, and both read full-band noise 6.4 dB low. Pieria's meter read
within 0.25 dB below and 0.13 dB above on every signal, 0.03 dB off on average, inside EBU Tech
3341's +0.2/−0.4 dB. The halfway value is where the length counts: with all eight phases of a
windowed sinc, full-band noise read 0.58, 0.19 and 0.02 dB low at 48, 96 and 192 taps a phase,
and a softly clipped mix 0.70, 0.49 and 0.27 dB low. Spending the length on the halfway value
alone, whose mirrored taps halve the multiplications, costs 64 multiplications and 128 additions
a sample, plus 16 (48 kHz) or 32 (44.1 kHz) for the second stage, where eight phases of 128 taps
would cost 1,024. On 3-minute files the job took 0.01 to 0.10 s more in stereo and 0.12 to 0.51
s more in 5.1, the crate's own oversampling no longer running, and stays 9 to 19 times faster
than Melete's ffmpeg command. β 4 leaves the widest margin inside Tech 3341's tolerance: a lower
β keeps more of the band's top and ripples more, and the worst readings were −0.21 and +0.16 dB
at β 3, −0.25 and +0.13 at β 4, −0.28 and +0.14 at β 5, −0.31 and +0.14 at β 6. No filter of
finite length reads every signal exactly: samples chosen so every sinc adds up at one point make
the band-limited peak grow without bound with their number. `loudnorm` measures after resampling
to 192 kHz and leaves out 7.1's last two channels whatever they are; on music-like audio it
agrees with `ebur128` within 0.1 LU, but it reads up to 0.2 LU lower on audio with energy near
the top of the band or at low rates and over 1 LU lower on 7.1, so BS.1770 as `ebur128` applies
it is the reference.

ffmpeg weighs unnamed channels as its default layout in every format tried but Opus: WAV
without a channel mask, PCM in Matroska and raw PCM read with only a channel count all measured
as 4.0 on four channels; an Opus track of mapping family 255, in Ogg, Matroska or MP4, at 1
each. The codec, not a new speaker value, says which: speaker 0 keeps one meaning for the
downmix and the converters, whose handling of family 255 this leaves as it was.

Date: 2026-12-05
