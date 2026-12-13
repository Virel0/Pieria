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
and of the signal at each eighth of the way to each neighbour (24-tap Kaiser-windowed sincs, β 7,
each phase scaled to unity gain: BS.1770's annex 2 oversamples four times, this eight, so a tone
anywhere in the band reads within 0.15 dB of its peak where an 8-tap Hann sinc read up to 0.64 dB
low at 18 kHz); samples that aren't numbers count as silence; each sample needs `ceiling / peak`
at most; the
gain is the least need over the 5 ms before, let back towards 1 over 100 ms, averaged over the 5
ms after, capped by the sample's own need, so no sample comes out over the ceiling, whatever the
rounding of the running average, and the gain moves smoothly.

How this differs from `loudnorm`: where one gain would push the true peak over the target or
the measured range is over the target range, `loudnorm` drops its linear mode for its dynamic
one, which rides the gain over time and squeezes the range. Pieria never does: the gain stays
as asked, the range stays as it was, and only peaks over the ceiling are held down, for a few
milliseconds each. A trailer whose loudness is in those peaks then comes out quieter than the
target, as in `loudnorm`'s dynamic mode. AAC's coding can lift a limited peak slightly over the
ceiling, as it lifted `loudnorm`'s.

Why: Melete's command asks for the linear mode, a level change that keeps the trailer as mixed;
`loudnorm`'s fallback reshapes the mix, which Melete didn't ask for. On the four test trailers of
the observation, levelled to -24 LUFS and -2 dBTP, Pieria's came out at -24.00, -23.99, -28.36
and -24.01 LUFS, true peaks -13.96, -13.20, -1.45 and -12.96 dBTP, ranges unchanged where the limiter didn't
act (0.1, 8.47 and 18.46 LU; 5.59 where it held the bursts down), against ffmpeg's -24.02, -24.01, -25.63 and -24.03 LUFS and -13.86, -13.14,
-1.65 and -12.89 dBTP: within 0.03 LU and 0.1 dB of ffmpeg's where its mode was linear; where
it wasn't, 2.7 LU quieter with the range kept, the true peak 0.2 dB above ffmpeg's and, as
ffmpeg's, over the ceiling after AAC (by 0.55 dB). The copied video's packets, times and flags equalled the
source's in all four. A 2.5-minute 1080p trailer with AAC stereo took 1.16 s for both passes
(`pieria loudness` then `pieria level`) against ffmpeg's 9.78 s, with 15 MiB of memory against
140 MiB; with AAC 5.1, 2.24 s against 16.13 s and 22 MiB against 176 MiB; the second pass alone
0.96 and 1.53 s against 5.62 and 5.91 s. The limiter works out the points between samples only
where a window's largest sample could pass the ceiling through the filter; elsewhere none can. All on arm64.

Date: 2026-12-13
