Decision: `pieria-dts` decodes DTS LBR (DTS Express) to its embedded stereo downmix, each part
measured against ffmpeg's decoder, and marks a frame complete only where it is taken as matching
ffmpeg's output. `LbrDecoder` decodes it (`LbrFrame::complete`) and refuses streams unlike those
measured (other rates, band limits, no embedded stereo downmix, other channel counts). Its
`Decoder` decodes a DTS-HD frame whose substream carries LBR alone through `LbrDecoder`, as a
frame of two channels at 48 kHz; with a core, the core is decoded and the frame marked
incomplete, as before. `pieria-audio` takes DTS Express streams and ends a job, as unsupported,
at the first frame that isn't complete, raw or in a container, so that the host leaves the
stream to ffmpeg rather than get a gap or unverified audio.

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
with fused multiply-adds, the other way round without them, which `lbr-drift.dtshd` checks. A frame is taken as not matching
ffmpeg's decoder, and is never complete, where any of these holds; false incompletes are
accepted, false completes are not:

- **Drift.** Each code set gets a drift estimate, 2^−24 · Σ |a_k| times the root of its impulse
  response's energy over 1,024 samples. A frame filtered with a set past 3e-7, or whose first
  16 samples take one, doesn't match. Over 1,584 measured frames (every uniform code and 56
  random sets, in subband 2 and in subbands 0 and 1), the first frame outside the LPC test's
  tolerance (3e-6 of each sample plus its block's RMS) came at 1.2e-6; under 3e-7 the worst was
  0.62 of the tolerance, and 0.65 over 40-frame runs.
- **Carried error.** A frame's error sounds on in the frames after through the filter's memory:
  after codes 14, codes 7 missed ffmpeg by 636 times the tolerance in their fourth frame. Pieria runs
  the exact filter alongside in double precision, and a frame whose samples stray from it by
  more than 6e-7 of their RMS doesn't match. Decided: 6e-7, the largest limit that let no
  measured frame outside the tolerance through. The first limit, 1e-4, did: over 1,200 runs of
  12 frames with random sets of drift 2e-7 to 1.2e-6, half after 3 frames of a set past 1e-6,
  it took 18 frames outside the tolerance as matching (the worst at 30.9 times it), and 2e-6
  still one (1.01 times, straying by 6.1e-7). At 6e-7 none was outside, the worst at 0.73, and
  none in 800 runs of other random sets (0.69 at worst); `lbr-carried.dtshd` checks it, where
  1e-4 takes 11 frames outside the tolerance as matching.
- **Divergence.** Some filters stable in exact arithmetic diverge in single precision, ffmpeg's
  included. Where a filtered sample passes 16, about 20 times the largest a subband can be read
  as, the frame keeps its samples as read and the filter starts over; a set whose drift passes
  1 counts as diverging too, as ffmpeg's might where Pieria's doesn't. No measurement tells that
  rule from its absence, as ffmpeg's filter grows where Pieria's does and Pieria's passes 16
  long before ffmpeg's reaches NaN; it is kept as a guard that costs only frames taken as not
  matching that do (7 in the observation doc's runs). ffmpeg's filter memory
  then holds NaN, which codes 8 keep (0 times NaN), so no filtered frame of that subband and
  channel matches until a frame whose samples aren't filtered replaces the memory.
- **Reach.** The 2 frames after one that doesn't match don't either: its samples sound on
  through the transforms' overlap (ffmpeg's output stayed NaN for 2 frames after the last frame
  its filter gave NaN in).

With these, the real track has 61 of its 151 frames taken as matching. The crafted stream
`lbr-drift.dtshd` checks that every frame taken as matching is within the LPC test's tolerance
of ffmpeg's output, error carried on from sets past the limit into sets within it included. How ffmpeg's decoder clears its filter memory when the stream's header
changes isn't measured, so a divergence is remembered across that.

With the residual part whole, frames that don't match stay incomplete, so that they aren't
passed off as correct: 61 of the real track's 151 frames are complete, every one within the
tolerance its comparison uses, 1e-6 of each sample plus its block's RMS plus 3e-8 (the worst at
0.81 of it), and frame 107, at 1.35 times it, isn't. A job of that track in `pieria-audio` ends
at its frame 13, the first incomplete one.

ffmpeg's builds don't agree past the drift limit: one for x86-64 without fused multiply-adds
differs from an arm64 build with them by up to 2.53 times the LPC test's tolerance in frames of
`lbr-drift.dtshd` that the earlier limits took as matching, and by up to 35.6 times past the
limit, where Pieria is within 5.05 (`docs/observations/dts-lbr.md`, "Another build"). Decided:
where ffmpeg builds disagree past the drift limit, the reference is an arm64 build with fused
multiply-adds, as measured.

Date: 2026-12-17
