Decision: `pieria_aac::sbr::read` reads a fill element's SBR data with the layout
`docs/observations/aac-sbr.md` and `docs/observations/aac-sbr-syntax.md` record, into fixed-size
structures, values as coded; meaning across frames is left to the decoder. Where the decoders
differ, it follows ffmpeg:

- extension type 14 is read as type 13 after 10 bits, which aren't checked; AudioToolbox gives
  no output for such a stream;
- a frame of more than five envelopes is refused, as ffmpeg refuses it;
- the two noise floor codewords per book that ffmpeg refuses (`aac-sbr-tables.md`) are refused;
- extended data is skipped to the fill element's end, as both decoders skip it; parametric
  stereo will read it.

The bits after a set first bit (4 in a single channel, 8 in a pair) are skipped. Data before any
header, and a header whose bands `Bands` refuses, are refused. Until the decoder that uses the
reader lands, `Decoder` keeps the SBR data of a frame's fill elements and still refuses the
frame as HE-AAC.

Why: SBR's only definition is a paid standard, so its layout is observed
(`mp3-and-aac-sources.md`). The SBR data is untrusted input: the reader allocates nothing, sizes
nothing from the stream, and is fuzzed (`fuzz/fuzz_targets/sbr.rs`).

Date: 2026-12-07
