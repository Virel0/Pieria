Decision: `pieria_aac::sbr::read` reads a fill element's SBR data with the layout
`docs/observations/aac-sbr.md` and `docs/observations/aac-sbr-syntax.md` record, into fixed-size
structures, values as coded; meaning across frames is left to the decoder. Where the decoders
differ, it follows ffmpeg:

- extension type 14 is read as type 13 after 10 bits, which aren't checked; AudioToolbox gives
  no output for such a stream;
- a frame of more than five envelopes is refused, as ffmpeg refuses it;
- the two noise floor codewords per book that ffmpeg refuses (`aac-sbr-tables.md`) are refused,
  and so are raw noise floors of 31 and a coupled pair's raw noise floor balances of 16 and up,
  which ffmpeg refuses and AudioToolbox, for 31 at least, decodes;
- a header ffmpeg refuses is refused: bands `Bands` refuses, a range of more copies than ffmpeg
  takes (`aac-sbr-patches.md`), and more than five noise bands;
- the last header's setup is carried from frame to frame as ffmpeg carries it: `read` takes the
  caller's setup, a header read replaces it, and a refused payload clears it, header and all.
  ffmpeg decodes the frames after a refused one without SBR until the next header, and the
  refused frame's header leaves no trace; AudioToolbox went on with that header after eight
  envelopes. With the setup in `read`'s hands, no caller can keep a stale one by mistake;
- extended data is skipped to the fill element's end, as both decoders skip it; parametric
  stereo will read it.

The bits after a set first bit (4 in a single channel, 8 in a pair) are skipped. Data before any
header is refused. `Decoder` keeps the SBR data of a frame's fill elements; a decoder made with
`Decoder::new_sbr` decodes it (`aac-sbr-decode.md`), and the others still refuse the frame as
HE-AAC.

Why: SBR's only definition is a paid standard, so its layout is observed
(`mp3-and-aac-sources.md`). The SBR data is untrusted input: the reader allocates nothing, sizes
nothing from the stream, and is fuzzed (`fuzz/fuzz_targets/sbr.rs`).

Date: 2026-12-07
