Decision: `pieria-dts` decodes DTS LBR (DTS Express) to its embedded stereo downmix, each part
measured against ffmpeg's decoder, and marks a frame complete only where every sample is taken
as within an audibility bound of ffmpeg's output: one step of 16-bit PCM. `LbrDecoder` decodes
it (`LbrFrame::complete`) and refuses streams unlike those measured (other rates, band limits,
no embedded stereo downmix, other channel counts). Its `Decoder` decodes a DTS-HD frame whose
substream carries LBR alone through `LbrDecoder`, as a frame of two channels at 48 kHz; with a
core, the core is decoded and the frame marked incomplete, as before. `pieria-audio` takes DTS
Express streams and ends a job, as unsupported, at the first frame that isn't complete, raw or
in a container, so that the host leaves the stream to ffmpeg rather than get a gap or unverified
audio.

Until every stage matched (stage 8 below), every frame was incomplete and `pieria-audio`
refused DTS Express up front. The frames complete since are held, over every crafted stream, to
1e-6 of each sample plus its block's RMS, plus 3e-8 for quiet blocks, of ffmpeg's output
(`tests/lbr_complete.rs`).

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

Stage 6, the second time samples chunk: grid 2's second and third bands and up to 12 entries,
each a subband index, its grid 3 values the first time the subband comes in the frame (those of
every subband up to `G3AvgOnlyStartSB` before the seventh entry, which the original bit rate
sets), a stereo byte and the first channel's samples, under the quantizer of the entry's
position. ffmpeg's decoder reads nothing after the entries, so neither does Pieria. A subband
read in part draws noise for its rest as it is read, at the full noise scale. It matches the
crafted streams `lbr-second.dtshd`, `lbr-second-24.dtshd` and `lbr-second-32.dtshd` against
ffmpeg's whole output to within 1e-6 of each sample plus its block's RMS, plus 3e-8 for
rounding where samples are small and for the floor ffmpeg adds in their frame without grid 1;
the real track without grid 1's stereo part matches to 3.1e-7.

Stage 7, grid 1's stereo part for the first pair: after 28 grid 3 averages (table 9-23 has 29),
each channel's `nMin` and a gain for each channel, group of 4 subbands and 32 samples, from a
measured table of powers of 2^(1/4), reached linearly from the point before, and the right
channel's sign flipped where a time sample's stereo byte says. It matches the crafted stream
`lbr-stereo.dtshd` against ffmpeg's whole output to within 1e-6 of each sample plus its block's
RMS, plus 3e-8 for the floor ffmpeg adds in its frame without grid 1, and the whole real track
in 150 of its 151 frames (129 dB from the difference). Indices past the table's 33, where
ffmpeg's gains come from past its table, make a frame not matching.

Stage 8, the floor: in a frame without grid 1 for the first pair, the noise of every subband
from 2 on at level 0, as ffmpeg's decoder adds it. With it the tonal stream `lbr-tonal.dtshd`
matches ffmpeg's whole output (its frames of the floor alone, RMS 4.4e-9, to 8e-15), so stage 1's
check now compares against that whole output instead of the output less the floor.

Filters with poles near the unit circle carry single precision's rounding on, so that the two
decoders drift apart (to 0.24 of the frame's RMS with every code 14), and ffmpeg is as far from
the exact filter as Pieria is: its output there is its own rounding, which can't be matched
without its exact arithmetic. Pieria computes the coefficients in single precision with fused
multiply-adds, the closest to ffmpeg of the arithmetic measured, and ffmpeg's coefficients as far
as its output shows: two sets past the drift limit decay and grow in ffmpeg's decoder as they do
with fused multiply-adds, the other way round without them, which `lbr-drift.dtshd` checks.

Decided: a frame is complete where every sample is taken as within one step of 16-bit PCM, 2^−15
of full scale, of ffmpeg's decode. Until 2026-12-18 it had to be within the LPC test's tolerance
(3e-6 of each sample plus its block's RMS), kept through a drift limit of 3e-7 on each code set
and a carried error limit of 6e-7; that left 61 of the real track's 151 frames complete and ended
a job at its frame 13, for differences that reach 0.01 of a step. Why one step of 16 bits: a
difference under it is less than 16-bit output can hold, at most −90 dB of full scale, and the
measurements support nothing tighter as a rule for every frame. The transforms' rounding alone
puts the real track's frames up to 2.98e-7 from ffmpeg's, 10 units in the last place of single
precision at that sample's size: one step of 24-bit PCM (1.19e-7) would leave 24 of its 151
frames out, among them a frame that was complete under the tolerance before, and a job would
still end at frame 13. Confirmed 2026-12-18; a listening test of the two decodes comes before
the change is relied on. False incompletes are accepted, false completes are not, as before: now
against this bound, and against both builds of ffmpeg measured, as the builds disagree where
filters carry rounding on (below).

Without ffmpeg at run time, a frame is taken as within the bound where these sum to no more than
it:

- **The transforms' rounding.** 2e-6 of the frame's peak plus 3e-8. Frames without LPC are
  within 1e-6 of each sample plus its block's RMS, plus 3e-8, of ffmpeg's in every crafted
  stream and the real track, and `tests/lbr_complete.rs` goes on holding the crafted streams'
  complete frames to that. A frame whose peak passes 15 times full scale is never complete.
- **The LPC syntheses.** Each filter runs three times side by side: in single precision with
  the coefficients of the recursion in fused multiply-adds, which gives the output; in single
  precision with those of the recursion that rounds each product, as a build without fused
  multiply-adds computes them; and in double precision, the exact filter. A frame's spread is
  the sum, over its five syntheses, of the most either single precision run strays from the
  exact one. Error carried on from earlier code sets shows in it for as long as it sounds, and
  it follows the samples' size, so a set far past the old drift limit passes where it is quiet
  and a set near it doesn't where it is loud. The output is taken as up to 64 times the spread
  from ffmpeg's. Decided: 64, four times the smallest factor tried that let no measured frame
  past the bound through. Over 84,900 frames of randomized runs measured against both builds, a
  factor of 1 took 9 frames past the bound of the arm64 build and 392 past that of the x86-64
  build as complete, a factor of 4 took 2 and 14, and 16, 32, 64 and 128 none; at 64 the worst
  complete frame is 0.10 of a step from either build. The second run is what covers the other
  build: `lbr-bound.dtshd` has frames within 0.5 of a step of the arm64 build and up to 69
  steps from the x86-64 build, which the first run's distance from the exact filter doesn't
  show (for that set, 57 times smaller than the second's over 3 frames of noise).
- **Reach.** A frame counts the largest spread of itself and the 2 frames before: their samples
  sound on through the transforms' overlap (ffmpeg's output stayed NaN for 2 frames after the
  last frame its filter gave NaN in).
- **Divergence.** Some filters stable in exact arithmetic diverge in single precision, ffmpeg's
  included. Where a filtered sample passes 16, about 20 times the largest a subband can be read
  as, the frame keeps its samples as read and the filter starts over; a set whose drift
  estimate (2^−24 · Σ |a_k| times the root of its impulse response's energy over 1,024 samples)
  passes 1 counts as diverging too, as ffmpeg's might where Pieria's doesn't, and so does a
  frame where the second run passes 16. ffmpeg's filter memory then holds NaN, which codes 8
  keep (0 times NaN), so no filtered frame of that subband and channel is complete until a frame
  whose samples aren't filtered replaces the memory. How ffmpeg's decoder clears its filter
  memory when the stream's header changes isn't measured, so a divergence is remembered across
  that.
- **Stereo gains.** A frame with a gain index past the measured table's 33 is never complete,
  nor the 2 frames after.

With these, all 151 frames of the real track are complete, the worst 2.98e-7 (0.0098 of a step)
from ffmpeg's decode, and a job of that track in `pieria-audio` runs to its end. No frame taken
as complete was past the bound in any measurement: the 84,900 frames above against both builds
(36,387 complete, where 45,037 are within the bound of one build and 43,028 of the other; the
runs and their measurement are the ignored tests of `crates/pieria-dts/src/lbr/tests/runs.rs`),
22,000 frames of the 2,000 runs the limits
before were set on, against the arm64 build (20,636 complete of 21,977 within it, the worst at
0.035 of a step), and the crafted streams against both builds (`docs/observations/dts-lbr.md`,
"The audibility bound"). The crafted streams `lbr-drift.dtshd`, `lbr-carried.dtshd` and
`lbr-bound.dtshd` check that every frame taken is within the bound of ffmpeg's decode, the last
in every sample against both builds' whole decodes and up to the loudest frames its writer
makes, and that the frames taken before stay within the LPC test's tolerance.

Decided 2026-12-19 (owner): the tonal part's DCT-IV runs through a 64-point complex FFT
(`lbr/synthesis/dct.rs`) instead of the sums of its definition. It rounds differently, so the
samples change, by at most 5.7e-6 (`lbr-bound.dtshd`, at a peak of 13) and 2.98e-7 on the real
track. Why: the sums took most of a frame's time, and with them a long track took twice as long
as with ffmpeg (`docs/benchmarks/2026-12-19-dts-lbr-fft.md`). The bound holds as worked out
above. The FFT's lines are nearer the exact transform than the sums' were, and the transforms'
share, 2e-6 of the peak plus 3e-8, still covers what they put between the two decoders: the
complete frames of the committed streams and the real track are within 4.2e-7 of their peak
plus 3e-8 of the arm64 build, where they were within 9.5e-7. The frames taken as complete are
the same as before in all 151 frames of the real track, the committed streams and the 91,600
frames of the randomized runs; none is past a step of either build, the worst at a factor of
64 now 0.062 of a step from the arm64 build and 0.096 from the x86-64 build (0.10 and 0.096
before), and differences stay within 12.6 and 8.9 times the spread, as before, so the factor
keeps its margin. The real track's worst frame is 1.79e-7 (0.0059 of a step) from ffmpeg's
decode. `tests/lbr_pinned.rs` pins the decoder's output on the committed streams to its bits.

ffmpeg's builds don't agree where filters carry rounding on: one for x86-64 without fused
multiply-adds differs from an arm64 build with them by up to 2.53 times the LPC test's tolerance
in frames of `lbr-drift.dtshd` that the limits before took as matching, and by up to 35.6 times
past the drift limit, where Pieria is within 5.05 (`docs/observations/dts-lbr.md`, "Another
build"). Decided: where ffmpeg builds disagree, the reference is an arm64 build with fused
multiply-adds, as measured, and a complete frame is within the bound of the x86-64 build too.

Date: 2026-12-18
