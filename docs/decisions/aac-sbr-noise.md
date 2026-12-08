Decision: `pieria_aac::sbr::Adjuster` adds SBR's noise as `docs/observations/aac-sbr-noise.md`
measured it: drawn from the 512-entry table `sbr_floor_measure.py` fitted from ffmpeg's output,
read by the range's width a slot from the stream's start, at sqrt(R Q / (1 + Q)) with
Q = 2^(6 - q), the copies' gains taking the rest of the energy, an energy floor of 2^-37 under
each gain, the noise held and raised by the limiter with the gains and smoothed by the same
weights. An adjuster starts its noise table and its smoothing afresh, the smoothing's history
holding its first slot's gains and noise; a header that changes the bands starts a new one,
which keeps the old one's smoothing history and sinusoid turn (`aac-sbr-decode.md`).

Where the two decoders differ, Pieria follows ffmpeg:

- **Subbands above the last limiter band:** where the copies stop short of the range's end
  and ffmpeg's limiter bands lose that end (`aac-sbr-adjust.md`), ffmpeg gives the subbands
  above the last edge neither copies nor noise, and so does Pieria. AudioToolbox keeps the
  range's end as an edge and gives them copies and noise, raised by the limiter. That is the
  difference `aac-sbr-bands.md` saw as AudioToolbox filling subbands no copy reaches; inside
  the limiter's bands both decoders give such subbands the noise alone.

Everything else measured here, the table and how it is read included, is the same in both.

Why: SBR's only definition is a paid standard, so the noise is measured
(`mp3-and-aac-sources.md`). The noise doesn't depend on the core, so decoding a stream and its
negated twin separates it exactly, and a table read this way predicts both decoders' noise to
within 2e-6 of its peak. With it, Pieria's test frames match ffmpeg's output from the stream's
first sample within 6e-6 of the peak, against 0.39 without the noise. Pieria follows ffmpeg
where the decoders differ, as `aac-decoder.md` does, since it takes over ffmpeg's jobs.

Date: 2026-12-07
