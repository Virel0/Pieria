Decision: `pieria_aac::sbr::Bands` sets up SBR's frequency bands from what
`docs/observations/aac-sbr-bands.md` measured: where SBR's range starts and stops, tabled by
core rate and header field, and rules for the master, high- and low-resolution and noise floor
tables, with the constants `sbr_freq_measure.py` found every measured table agrees with. It
refuses a header ffmpeg refuses as its bands go, so the decoder can do what ffmpeg does then:

- a range that ends at or before it starts, or spans more subbands than ffmpeg takes at the
  core rate: 32 for cores of 24000 Hz and up, 35 at 22050 Hz, 48 below;
- a master table that would hold a band of no width, or no bands;
- a crossover that leaves fewer than one band;
- a core rate or start field at which no header decoded in both decoders: cores of 64000 Hz and
  up, 7350 Hz, and the lowest start fields at the higher rates.

Why: SBR's only definition is a paid standard, so its bands are measured
(`mp3-and-aac-sources.md`). Rules found to fit every measured table, rather than every table
listed, keep the code small, and the script that found them checks them again on each run. Where
the decoders differ, Pieria follows ffmpeg, as `aac-decoder.md` does: ffmpeg refuses these
headers, and it's ffmpeg's jobs Pieria takes over.

Date: 2026-12-05
