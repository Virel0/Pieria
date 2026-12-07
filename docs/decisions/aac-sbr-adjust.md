Decision: `pieria_aac::sbr::Adjuster` scales SBR's copies to the envelopes by the gains, limiter
and smoothing `docs/observations/aac-sbr-adjust.md` measured, with its constants tabled from
`sbr_adjust_measure.py`. Where the two decoders differ, Pieria follows ffmpeg:

- **Copies above the last limiter band:** where the copies stop short of the range's end, the
  limiter bands can lose that end as an edge, and the copies above the last edge get no gain.
  ffmpeg leaves them empty, and so does Pieria. AudioToolbox keeps the range's end as an edge
  and the copies with it. This is where `aac-sbr-patches.md` saw ffmpeg empty the copies in a
  band they don't fill.

The noise floors' share of the energy, and the noise itself, are `aac-sbr-noise.md`'s; the
sinusoids are `aac-sbr-sinusoids.md`'s.

Why: SBR's only definition is a paid standard, so the gains are measured
(`mp3-and-aac-sources.md`). Both decoders give the same gains in every case measured except
where the copies stop short of the range's end, and with the measured constants Pieria's test
frame, limited and smoothed, matches ffmpeg's output to within SBR's noise. Pieria follows
ffmpeg where the decoders differ, as `aac-decoder.md` does, since it takes over ffmpeg's jobs.

Date: 2026-12-07
