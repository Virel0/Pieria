Decision: `pieria_aac::sbr::Patches` gives the copies of the core's subbands that fill SBR's
range by the rule `docs/observations/aac-sbr-patches.md` measured, with its goal subband tabled
by core rate. Where the two decoders differ, Pieria follows ffmpeg:

- **Too many copies:** a range the rule fills with more copies than ffmpeg takes is refused,
  as ffmpeg refuses it ("Too many patches") and decodes the core alone, upsampled.
- **Subbands no copy reaches:** left empty, as ffmpeg leaves them. AudioToolbox fills them with
  SBR's noise (`aac-sbr-bands.md`).
- **Copies in a band they don't fill:** where a low-resolution band holds subbands no copy
  reaches, ffmpeg leaves its copied subbands empty too, and AudioToolbox keeps them. That is
  the envelope's gain, not the copies: the change that adjusts the envelopes follows ffmpeg.

Why: SBR's only definition is a paid standard, so the copies are measured
(`mp3-and-aac-sources.md`). AudioToolbox's copies fit the rule in every header measured, and
ffmpeg's do outside bands the copies don't fill, so the rule is the copies themselves. Pieria
follows ffmpeg where the decoders differ, as `aac-decoder.md` does, since it takes over
ffmpeg's jobs.

Date: 2026-12-07
