# AAC's coupling channel elements, as observed

A coupling channel element (element type 2) carries a channel that isn't output: a decoder adds
it to other channels, each at a gain of its own. Neither ffmpeg's encoder nor AudioToolbox's
writes one, so its layout and effect were learned from crafted frames decoded by ffmpeg 9.0.2's
decoder (`-c:a aac`) and Apple's AudioToolbox through ffmpeg (`-c:a aac_at`), run as black
boxes. No ISO text, transcription or decoder source was read.
`crates/pieria-aac/src/tables/cce_measure.py` builds the frames and prints what the decoders
gave. `docs/decisions/aac-coupling.md` says what Pieria follows.

Each measurement's frames hold a channel pair, tag 0, with a 1 on the first line of band 1 on
the left and band 9 on the right, at 48000 Hz; the coupling element under test, whose own
channel has a 1 on the first line of band 6 (line 24) unless said otherwise; and a fill element
of one byte after it, so that a misread shows as an error. Lines are read back out of the decoded
audio by projecting it onto the transform's windowed cosines, as `aac-tables.md` describes, in
units of a quantized 1 at the channel's scale factor, to 4 decimals.

## The element's layout

After its 3-bit type, read in this order:

- a 4-bit tag;
- a switching flag: 0 dependent, 1 independent (below);
- a 3-bit target count, less one;
- for each target: a flag, 1 for a channel pair and 0 for a single channel; the 4-bit tag of
  that element; for a pair, a flag for its left channel and one for its right;
- a domain flag (below), a gain sign flag and a 2-bit gain scale;
- a channel stream, laid out as a single channel element's after its tag (`aac-syntax.md`);
- each gain list after the first. A dependent element starts each with a flag: 1 for one gain
  for the whole channel, then one scale factor codeword; 0 for one codeword for each band of the
  element's channel that has a code book, group by group. An independent element has no flag
  and one codeword.

A target counts one gain list, but a pair with both flags set counts two, one for each channel.
The first list is a gain of 1, without bits. A pair with neither flag set takes one list for both
channels; with the left flag alone, the left channel alone; with the right flag alone, the right.
Targets measured, each list's line 24 against its gain: the pair's left and a single, with a
common gain of 2 on the single's list; a single, then the pair with both flags; the pair with
neither flag, then a single.

Wrong layouts showed: with one codeword for every band up to the channel's last coded one, rather
than for coded bands alone, the fill element after it misread, and ffmpeg made the frame an
error. With one per-band codeword fewer than the coded bands, the same, for noise bands and
intensity bands as for book 1.

## Gains

A gain value v gives 2^(-v 2^s / 8), where s is the 2-bit scale. Common gains at every scale with
values -3, -1, 1, 2 and 5 landed on that law to the 4 decimals read, whatever the sign flag.
Per-band values are each band's codeword added to the ones before, from 0, and with the sign
flag set the sum's lowest bit is the gain's sign (1 negative) and the rest, shifted down, its
value: steps 1 then 1 give -1 then 2^(-1/4); steps -1 then -2 give -2^(1/4) then -2^(1/2), at
scale 1. The sum runs on through a short window's groups: steps 1 and 2 on band 3 of a first
group of 4 windows and a second of 1 gave 2^(-1/8) to all four windows and 2^(-3/8) to the
fifth.

ffmpeg follows the law into large gains, past `f32`'s range: per-band steps of -30 at scale 0
gave 13.5, 181, 2440 and on to 5.93 million on six bands, as the law has them, and steps of -60
at scale 2 gave NaN on every line. With three coded bands of a 2 at scale factor 204, at scale 3,
per-band steps of -16, 0, 0 (2^16) gave a peak of 3.47e5 on the right channel, steps of -30,
-2, 0 (up to 2^32) a peak of 1.82e10, and steps of -60, -60, -7 (up to 2^127) no finite
sample at all.

## Where a dependent element is added

A dependent element's channel is decoded to a spectrum, through its own TNS, and added to each
target channel's spectrum, line for line, at its list's gains, band by band of the element's own
bands. The domain flag says when:

- **0: before the target's TNS.** With an upward TNS filter of order 1 over the left target's
  bands, the element's line 24 came out as 1, -0.5878, 0.3455, -0.2031, 0.1194, -0.0702 on
  lines 24 to 29: through the target's filter.
- **1: after it.** The same target gave 1 on line 24 and 0 on the others.

Either way it comes after M/S and intensity: added to the left of a pair coded M/S on every band,
or with an intensity band 6 on the right, it stayed on the left. With TNS in the element's own
channel and none in the target, lines 24 to 27 (band 6) came out through the element's filter,
in both domains.

The element's window needn't be its target's. A short element's windows 0 and 1, with a 1 on
line 12 of each, added 1 to a long target's lines 12 and 140, in the long window's units; a long
element's line 24 added 1 to a short target's window 0 line 24, in the short window's units.
The spectrum goes in index for index, window w's line k at 128 w + k, in the target's units.

## Independent switching

An independent element's channel is decoded to samples, through its own windows and overlap, and
added to each target channel's output at its list's one gain. Decoded as a mono stream's single
channel elements, the same channel streams gave the samples added, times the gain, to within
1.5e-8: in long windows; at a gain of 2 (scale 0) on one list; with the sign flag and scale 3;
through long, start, short, stop and long windows; and through Kaiser-Bessel-derived windows then
sine ones.

## A frame without the element

ffmpeg adds an element in every frame once it has decoded one, as the last frame had it. With a
dependent element in frame 2 alone of eight, line 24 read 1 in frames 2 to 6; with an
independent one, 0.4935 in the same frames, the last frame's output added again.

## Targets, tags and programs

A frame's coupling element needs a program configuration that lists its tag. With
configuration 2 and no program, with a program that lists no coupling element, and with one that
lists tag 1 for an element tagged 0, ffmpeg made every frame an error. The program's switching bit for the element changes nothing: the element's
own bit decides. A program that lists tag 0 twice takes one element tagged 0.

- A target the program doesn't have is stepped over, its lists read: targets pair 1, not in the
  program, then pair 0, with common gains 2, 4 and 8, gave pair 0 the gains of 4 and 8.
- Two elements in a frame each add: one on the left and one on the right added a line each, and
  two on the left, one in each domain, added 2.
- An element before its targets in the frame adds the same.
- The same element twice in a frame is an error.
- A noise band in the element's channel adds noise to its targets, at the same energy law as a
  channel's: a band at energy 0 above the global gain gave each target channel 32 on its four
  lines, summed as squares. An intensity band adds nothing.

### A change of program

Where the change keeps the channel elements, the element's output went on, measured as each
output frame's departure from the element's channel decoded alone, with silence where it was
missing (2e-9 for an independent element, 7e-9 for a dependent one, throughout):

- two front pairs, then from frame 4 the same with the second pair named a back pair;
- configuration 2 with the program in every frame;
- a program without the element in frames 0 to 3, then one with it from frame 4: nothing
  added before, the element from frame 4 on, as from a stream's start.

Where the layout loses the element, ffmpeg went on adding it as the last frame had it: with
the program in frames 2 to 5 of a configuration 2 stream, and with a program without the
element from frame 4, every frame after departed by 3e-2, the element's level.

With an independent element in every frame of eight and a new program in frame 4 naming pair 1
instead of pair 0, the element's output after the change followed no rule found. With the new
program listing the element alone, by its old tag or by tag 1, nothing was added from frame 4 on.
With the new program listing tag 1 and then tag 0, and the frames carrying tag 0 alone, the
element's output went on as if nothing had changed.

## Channel counts

ffprobe counts a program's channel elements, without its coupling elements: a pair with one
coupling element gave 2 channels, a single and a pair with two gave 3, in a Matroska config and
in an ADTS stream's first frame.

## AudioToolbox

AudioToolbox gave no samples for any stream whose frames carry a coupling element, dependent or
independent, and decoded the same stream without the element.

## Test streams

`cce_measure.py` writes `crates/pieria-aac/tests/files/cce-dependent.aac`,
`cce-independent.aac` and `cce-changes.aac`, 16 frames each of random channels in random long, start, short and stop
windows, with M/S and TNS, and every fourth sample of ffmpeg's decode of each. The first has a
single and a pair, and two dependent elements: one before TNS on a pair the program lacks, the
pair and the single, with per-band gains and signs; one after TNS on the pair's left and the
single. The second has a pair and two independent elements. The third, under configuration 2
with a program in every frame, has two pairs and an independent element, and from frame 8 its
program names the second pair a back pair.
