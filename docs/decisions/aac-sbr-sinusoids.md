Decision: `pieria_aac::sbr::Adjuster` adds the sinusoids each envelope flags as
`docs/observations/aac-sbr-sinusoids.md` measured them: in the middle subband of each flagged
high-resolution band, at sqrt(R / (1 + Q)), turning by -(j (-1)^t)^l slot by slot, in place of
that subband's noise; the copies of the envelope band that holds it take the noise's share; the
limiter's boost counts and raises the sinusoid but doesn't hold it; and its level isn't
smoothed. The caller says which envelopes a sinusoid covers: for a FIXFIX grid, every envelope
of the frame that flags it.

The two decoders agree on everything measured here, so there is no difference to follow.

Why: SBR's only definition is a paid standard, so the sinusoids are measured
(`mp3-and-aac-sources.md`). The rule fits both decoders within 2e-5 of the levels read, and
Pieria's test frames with moving sinusoids match ffmpeg's output within 2e-6 of the peak,
against 0.53 without them.

Date: 2026-12-07
