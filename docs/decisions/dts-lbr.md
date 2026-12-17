Decision: `pieria-dts` decodes DTS LBR (DTS Express) in stages, each measured against ffmpeg's
decoder, and keeps every LBR frame marked incomplete until the whole decode matches it. Its
`Decoder` refuses LBR as before: a DTS-HD frame whose substream carries LBR without a core is
`Error::Unsupported`, with one the core is decoded and the frame marked incomplete;
`pieria-audio` refuses a DTS Express stream up front and ends a job at a frame with LBR, so the
host leaves either to ffmpeg. A separate `LbrDecoder` decodes what is measured so far, the tonal
part of the embedded stereo downmix, and marks each frame incomplete (`LbrFrame::complete`); it
refuses streams unlike those measured (other rates, band limits, no embedded stereo downmix,
other channel counts). LBR is to be decoded for hosts only once every stage matches ffmpeg's
decoder on real and crafted streams within a stated tolerance; until then any stage would be
unverified audio.

Its details come from three sources, recorded per detail in `docs/observations/dts-lbr.md`:

- **ETSI TS 102 114 v1.6.1 clause 9**: the LBR header, chunk IDs, lengths and checksum, the
  frame's 16 subframes, the code trees of tables 9-58 to 9-60, grid 1's scale factor syntax,
  the LFE ADPCM, and the tables of 9.9.
- **US 7,548,853**, DTS's patent on the codec, read as a written source: how grid 1 values are
  dequantized and spread over the high resolution grid, noise substitution for missing samples,
  the stereo grid's meaning and the inverse hierarchical filterbank's structure.
- **Measurement**, of a real stream's own consistency and of ffmpeg 9.0.2's decoder as a black
  box, never its source: the bit order (least significant bit first), the escape's length
  (n + 1 bits where table 9-18 prints n + 4), the tonal groups' positions, the checksum, the
  channels ffmpeg outputs and which chunks feed them, and that its output is the sum of a tonal
  and a residual part, and the residual part's noise generator, subband transform and grid 1
  scaling.

Why: ffmpeg's decoder decodes DTS Express, so a decoder that matches it only in part would give
a host other audio than it gets now. The specification's clause 9 leaves too much out to be
followed alone: the time sample syntax, the LPC coefficient mapping, the high resolution grid's
construction, the filterbank's windows and scaling, and the random generator for noise
substitution, which the observations list. The patent explains the design but gives none of
these in a form a decoder can use. Reading ffmpeg's source would settle them and is ruled out,
so they have to be measured, as the core's missing code books were (`dts-code-books.md`), and
recording each detail's source keeps that line visible. The measurements so far settle the
stream's framing and three of its code families exactly (all 5,076 grid 1 bands of a real
stream end where they should, and the LFE's starting value matches the frame before's last
sample at every boundary), so later work builds on checked ground.

Stage 1, the tonal part, matches: the crafted stream in the crate's tests, against ffmpeg's
output less its floor of noise for the undecoded residual part, to within 1e-6 of each sample
plus its block's RMS (the transforms round differently), with 1e-14 for the floor's rounding;
and the real track's tonal part to within 2.4e-7.

Stage 2, grid 1's noise in subbands 2 to 9, matches the crafted stream `lbr-noise.dtshd`
against ffmpeg's whole output to within 1e-6 of each sample plus its block's RMS, plus 3e-8 for
the floor ffmpeg adds in the subbands not decoded yet. Where a frame has no grid 1 chunk for the
first pair, Pieria adds no noise of its own, though ffmpeg adds that floor of noise at grid 1's
lowest level (at most 2.4e-8, about −150 dB): it is left out until the residual part is whole,
so that stage 1's check, against ffmpeg's output less that floor, holds as it is. The switch
that makes LBR reachable replaces that check with one against ffmpeg's whole output.

Stage 3, grid 1's noise in subbands 10 to 31, with the aliasing cancellation between
neighbouring subbands and grid 1's values kept as bytes, matches the crafted stream
`lbr-high.dtshd`, which has grid 1 in every frame so that ffmpeg adds no floor of its own,
against ffmpeg's whole output to within 1e-6 of each sample plus its block's RMS. Grid 1
chunks cut short are read as ffmpeg reads them, averages past the chunk's end included, which
the crafted stream `lbr-cut.dtshd` checks the same way.

Stage 4, the time samples of subbands 2 to 5 (the first time samples chunk) under every
quantizer, with grid 2's first band and grid 3's values for subbands 4 and 5, matches the
crafted stream `lbr-samples.dtshd` against ffmpeg's whole output to within 1e-6 of each sample
plus its block's RMS, plus 3e-8 for the floor ffmpeg adds in its frame without grid 1. The
quantizers `maxSB` moves are a measured table, and subband 2's LPC is left out: the real track's
codes leave its samples as they are, and the mapping isn't settled.

Stage 5, the time samples of subbands 0 and 1 and the LPC synthesis of subbands 0 to 2. Subband
2's filter runs in the left channel only (the right keeps the samples as read), with its
measured code table, step-up recursion and the frame's first 16 samples taking the frame
before's codes; it matches the crafted stream `lbr-lpc.dtshd` against ffmpeg's whole output to
within 3e-6 of each sample plus its block's RMS: the filter carries the transforms' rounding on.
Subbands 0 and 1, from the high resolution grid chunk, with their quantizers, stereo bytes,
scale factors and LPC for each half of the frame in each channel, match the crafted stream
`lbr-low.dtshd` to within 1e-6 of each sample plus its block's RMS, plus 3e-8 for the floor
ffmpeg adds in its frame without grid 1. The real track without its second time samples chunks
and grid 1's stereo part matches to 3.3e-7.

Filters with poles near the unit circle carry single precision's rounding on, so that the two
decoders drift apart (to 0.24 of the frame's RMS with every code 14), and ffmpeg is as far from
the exact filter as Pieria is: its output there is its own rounding, which can't be matched
without its exact arithmetic. So each code set gets a drift estimate, 2^−24 · Σ |a_k| times
the root of its impulse response's energy over 1,024 samples, which follows the measured
distance between the decoders within a factor 0.1 to 11. A frame filtered with a set past
1e-6 (or whose first 16 samples take one) is taken as not matching ffmpeg's decoder: of the
measured sets under it, none passed 3.5e-6 of the frame's RMS, within the LPC test's tolerance,
and the real track's sets all stay under 7.8e-7. Some filters stable in exact arithmetic
diverge in single precision, ffmpeg's included (every code 15 gives NaN from the fourth frame):
where a filtered sample passes 16, about 20 times the largest a subband can be read as, the
frame keeps its samples as read, the filter starts over, and the frame doesn't match either.
Every frame is incomplete until the residual part is whole; after that, frames that don't match
stay incomplete, so that they aren't passed off as correct.

Date: 2026-12-17
