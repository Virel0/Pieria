Decision: `pieria level FILE OUT --gain DB --true-peak DBTP [--bitrate KBPS] [--rate HZ]` levels a
trailer as Melete's second `loudnorm` pass does in effect, by one steady gain: it decodes the
first audio stream, folds it to channels AAC holds where it must (as `aac-conversion.md`),
resamples it to `--rate` (48 kHz by default, as `aresample=48000`), multiplies it by the gain,
holds it under the true-peak ceiling with `pieria-compress`'s limiter, encodes it as AAC (256
kbit/s by default), and writes one MP4 file, its index first, with the source's first H.264 or
HEVC video track copied sample for sample (times, composition offsets, sync samples, edit list's
start, and the `avcC` or `hvcC`, `colr`, `pasp` and `btrt` boxes) by `pieria-fmp4`'s whole-file
writer, which lays the samples out in chunks of up to a second, picture and sound interleaved by
time (`docs/observations/trailer-levelling.md`). The host works the gain out from `pieria
loudness` (target less integrated loudness) and decides whether to level at all, as Melete does
with the first pass. Only MP4 and QuickTime sources with H.264 or HEVC are taken; others give
status 4, so the host runs ffmpeg.

Edits: the video's edit list shows every frame, from its first composition offset on, for as long
as its frames last (the offset moves the frames; it cuts none); the sound's skips the AAC
encoder's priming. A source track that starts late, after empty edits, starts as late: its empty
edits become one empty edit (media time -1) before its own.

The limiter looks 5 ms ahead. Each sample's peak is the largest, over the channels, of the sample
and of the signal at each eighth of the way to each neighbour (128-tap Kaiser-windowed sincs, β 4
as the loudness meter's long filter, each phase scaled to unity gain: BS.1770's annex 2
oversamples four times, this eight); samples that aren't numbers count as silence; each sample
needs `ceiling / peak` at most, the ceiling taken 0.2 dB lower. That headroom is for sharp onsets
near the top of the band, which ring between their samples further out than any workable filter
reaches: a full-scale 21 kHz burst after a quiet stretch peaked 0.16 dB over what 128 taps read,
by a sinc 8,000 samples long, and with 24 taps and no headroom such bursts at 17, 19 and 21 kHz
came out 0.21, 0.40 and 0.72 dB over the ceiling (now 0.19, 0.19 and 0.09 dB under). Steady audio
comes out that 0.2 dB under the ceiling. The gain is the least need over the 5 ms before, let
back towards 1 over 100 ms, averaged over the 5 ms after, capped by the sample's own need, so no
sample comes out over the aim, whatever the rounding of the running average, and the gain moves
smoothly.

How this differs from `loudnorm`: where one gain would push the true peak over the target or
the measured range is over the target range, `loudnorm` drops its linear mode for its dynamic
one, which rides the gain over time and squeezes the range. Pieria never does: the gain stays
as asked, the range stays as it was, and only peaks over the ceiling are held down, for a few
milliseconds each. A trailer whose loudness is in those peaks then comes out quieter than the
target, as in `loudnorm`'s dynamic mode. AAC's coding can lift a limited peak slightly over the
ceiling, as it lifted `loudnorm`'s.

Why: Melete's command asks for the linear mode, a level change that keeps the trailer as mixed;
`loudnorm`'s fallback reshapes the mix, which Melete didn't ask for. On the four test trailers of
the observation, levelled to -24 LUFS and -2 dBTP, Pieria's came out at -24.00, -23.99, -28.48
and -24.01 LUFS, true peaks -13.96, -13.20, -1.16 and -12.96 dBTP, ranges unchanged where the
limiter didn't act (0.1, 8.47 and 18.46 LU; 5.43 where it held the bursts down), against ffmpeg's
-24.02, -24.01, -25.63 and -24.03 LUFS and -13.86, -13.14, -1.65 and -12.89 dBTP: within 0.03 LU
and 0.1 dB of ffmpeg's where its mode was linear. Where it wasn't, Pieria's came out 2.9 LU
quieter with more of the range kept and, as ffmpeg's, over the ceiling after AAC: by 0.84 dB
against ffmpeg's 0.35 dB, AAC's coding lifting the 4 ms bursts the limiter had held 0.2 dB under.
The copied video's packets, times and flags equalled the source's in all four. A 2.5-minute 1080p
trailer with AAC stereo took 1.13 s for both passes (`pieria loudness` then `pieria level`)
against ffmpeg's 9.73 s, with 16 MiB of memory against 135 MiB; with AAC 5.1, 2.08 s against
16.20 s and 21 MiB against 176 MiB; the second pass alone 0.92 and 1.47 s against 6.19 and 5.17
s. The limiter works out the points between samples only where a window's largest sample could
pass the ceiling through the filter; elsewhere none can. All on arm64.

Date: 2026-12-13
