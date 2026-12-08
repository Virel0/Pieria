# SBR's decoder, as observed

The earlier SBR observations measured the parts: the bands (`aac-sbr-bands.md`), the filter
banks (`aac-sbr-qmf.md`), the copies (`aac-sbr-patches.md`), the gains, noise and sinusoids of
one envelope (`aac-sbr-adjust.md`, `aac-sbr-noise.md`, `aac-sbr-sinusoids.md`) and the layout of
a frame's data (`aac-sbr-syntax.md`). This file records what joins them into a decoder: how a
frame's values become levels, where its envelopes start and end, what the pointer does, how a
coupled pair shares its levels, and what carries from frame to frame, including across header
changes, frames without SBR data and refused frames. SBR is defined only by the paid ISO/IEC
14496-3, which wasn't read, nor any transcription of it or any decoder's source. The model that
wrote this had met descriptions of SBR in its training and used them only to choose what to try.

All of it is ffmpeg 9.0.2's own decoder (`-c:a aac`). AudioToolbox wasn't compared at this
stage: its output differs in the high band's detail (`aac-sbr.md`), so only band energies could
be compared, and that was left for later.

## The method

The rules were found by decoding crafted frames with Pieria's decoder under candidate rules and
comparing the output with ffmpeg's sample by sample. Every frame is a 24000 Hz core of lines of
1 or -1 with signs drawn per frame, then the SBR data in a fill element. Under the right rule a
frame matches within about 1e-6 of the stream's peak, the precision of 32-bit floats through
both banks; a wrong rule misses by 1e-3 to 1 of the peak. The candidates were switched in a
scratch build and aren't in the code. `crates/pieria-aac/src/tables/sbr_decode_measure.py`
writes seven test streams covering the rules and ffmpeg's output for them, and checks what
ffmpeg refuses; the decoder's tests decode the streams whole and compare every sample.

Besides the streams aimed at one rule, random streams were decoded whole: 150 single channels of
random grids, pointers, sinusoids and steps across time under random header settings; 15 pairs
coded apart; 30 coupled pairs; and 1,000 single channels with header changes, frames without
SBR data and refused frames. The first three sets matched in every frame, the last in 998 of
1,000 streams (see "What doesn't match").

The rules marked *(later)* below were found after the decoder first followed ffmpeg, from 8 of
those streams (then 60) that it didn't match. Each was shrunk to the fewest frames that still
differed, and the candidate that matched kept. `sbr-decode-transitions.aac` holds a case of each
in one stream; the list under "What sbr_decode_measure.py printed" doesn't show its misses, so
each rule's line says what the decoder without it missed that stream by, as a share of its peak
of 4.25.

## Values into levels

- **Steps across frequency** add to the band below; the first band is the raw value.
- **Steps across time** add to the same band of the envelope before: within a frame, the
  envelope before; for a frame's first, the last frame's last; at the stream's start, 0. When
  the resolution changes, a high-resolution band starts from the low-resolution band holding its
  lower edge, and a low-resolution band from the high-resolution band starting at its lower
  edge. The step size changing (3 dB and the 1.5 dB a single fixed envelope takes) doesn't
  rescale the number carried. A header that changes the bands keeps the numbers by band index.
  Noise floors follow the same rules.
- **Rows** *(later)*: ffmpeg keeps the numbers in a row per envelope of the frame, and one per
  noise envelope; each envelope writes its row as far as its bands go, and steps from the row
  before it, the first from a row holding a copy of the last frame's last. Past the bands an
  envelope writes, a row keeps what an earlier frame's envelope in the same place left, and an
  envelope of more bands, after a header that adds some or a change of resolution, steps from
  that. One array overwritten by envelope after envelope missed the test stream by 0.031; noise
  floors the same way, by 0.011.
- **A frame refused for a noise floor** *(later)*, its levels in range, leaves its envelopes'
  numbers for the next frame's steps, but not its noise floors'. Keeping neither missed by 0.88,
  keeping both by 3e-4 in a scratch stream.
- **What a refused frame's values leave** *(2026-12-08)*: ffmpeg reads the values in the
  stream's order (a coupled pair channel by channel, envelopes then noise floors; other pairs
  both channels' envelopes, then both channels' noise floors) and stops at the first number
  out of range. Every number read until then stays in its row, the one out of range included
  (ffmpeg names it as a byte: -1 as "env_facs_q 255"), but the row holding the last frame's
  last isn't replaced, for envelopes or noise floors; a frame refused for a noise floor
  therefore leaves its envelopes whole, as above. The next frame's first envelope steps from
  that row under the resolution of the refused grid's last envelope, whether or not its
  values were reached. Measured in crafted mono and pair streams, each against one rule taken
  out: keeping the resolution from before missed by 0.3; keeping no row by up to 1.0 (a wider
  header's first envelope stepping from a row the refused frame wrote, copied on by a
  narrower frame); dropping the number out of range by 0.2, where ffmpeg then refuses the
  next frame for stepping from it ("env_facs_q 226"); keeping no noise row by 0.9; and reading
  a coupled pair's second channel before its first channel's noise floors by 9e-4.
- **Levels**, as the adjustment measured them: an envelope value v is 2^(v/2 - 31) in 1.5 dB
  steps and 2^(v - 31) in 3 dB steps; a noise floor q is Q = 2^(6 - q).
- **The gain cap:** no copy's gain goes past 1e5, limiter or not (also at limiter gains 3,
  which sets no limit). It shows where the core is quiet, as at the stream's start: a first
  frame of four envelopes at levels 28 to 40 in 3 dB steps missed by 0.06 to 0.43 without the
  cap, and capping at 2^16.0 to 2^16.8 in steps of 2^0.1 found the least error at 2^16.6
  (7e-4); 1e5 itself matched within 1.2e-6.
- **Out of range:** ffmpeg refuses a frame whose levels, after the steps, fall below 0 or rise
  past 127 ("env_facs_q 128 is invalid", in either step size), or whose noise floors leave 0 to
  30. Levels past 2^29 (121 and up in 1.5 dB steps, 61 and up in 3 dB steps) it reports as an
  "envelope scalefactor overflow" and nearly empties the band: an empty band matched within
  2e-3 of the peak, where the level as decoded missed by 6e4 times the peak. A coupled pair's
  level overflows the same way, at twice the energy before the balance shares it out: 118
  passes and 119 overflows in 1.5 dB steps, 59 and 60 in 3 dB steps, whatever the balance
  (0, 12, 20 or 24); emptying both channels' band matched within 1e-3 of the peak, as for a
  single channel, where the level as decoded missed by 4e4 to 7e4 times the peak.
  *(later)* The band isn't emptied: it takes the energy floor, 2^-37, as its level. Scanning
  energies 2^-50 to 2^-21 in a scratch build, 2^-37 matched within 5.6e-7 and 3.8e-7 of the
  peak in two streams, the next best (2^-38) by 2.5e-4. A coupled pair shares the floor out
  by the balance, without the factor 2: within 1e-6 at balances 4, 12 and 18, where the floor
  unshared missed by up to 4e-4 and with the factor 2 by 1e-4. `sbr-decode-overflow.aac` and
  `sbr-decode-overflow-pair.aac` hold one of each: an empty band misses them by 4.6e-4 and
  3.2e-4.

## A coupled pair

The second channel's values are balances. For a band with level value v (step size s, 1.5 dB or
3 dB, so s = 1/2 or 1) and balance b, let r = 2^(2 s (b - 6 / s)): the first channel's share
over the second's grows by a factor of 2 a step in 1.5 dB steps and 4 in 3 dB steps, equal at 12
and 6. The first channel takes 2 * 2^(v s - 31) * r / (1 + r), the second 2 * 2^(v s - 31) / (1
+ r). Noise floors work alike with Q = 2^(6 - q), r = 2^(2 (b - 6)), in 3 dB steps under either
header: 2 Q r / (1 + r) and 2 Q / (1 + r). Each matched within 1.2e-6 over balances spread
around the centre; for the levels, the candidates without the factor 2, or with steps of 2 or 8,
missed by 0.07 or more; for the noise floors, by 2e-4 or more. ffmpeg refuses balances past 63
("env_facs_q 128 is invalid": it doubles them) and noise floor balances past 15.

## The time grid

Slots count from the frame's first; a frame's last envelope may run up to six slots into the
next frame, which the analysis reaches with the frame's own samples. A step field f spans
4 f + 4 slots.

- **Class 0** splits slots 0 to 32 evenly into 1, 2 or 4 envelopes.
- **Class 1** runs from slot 0 to 32 + 2 v (v its border field), steps back from the end, the
  first next to the end.
- **Class 2** runs from 2 v to 32, steps forward.
- **Class 3** runs from 2 v0 to 32 + 2 v1, its first steps forward from the start and the rest
  back from the end.

Classes 0 and 1 start at slot 0 even after a frame that ran past 32: with the start at the slots
the last frame reached instead, class 1 frames after ones ending at 34 missed by 0.01 to 0.03,
and from 0 they matched within 6e-7. The current frame works those slots out, so they count in
its energies, noise and smoothing, but what comes out there is the last frame's high band.
Borders that don't rise are refused, silently.

**Gaps:** where a frame of class 2 or 3 starts past the slots the last frame reached, the high
band in between isn't empty: ffmpeg keeps two buffers of the high band that take turns frame by
frame, frames without SBR included, and the gap shows what the buffer held from the frame
before last. Empty gaps missed by 1e-3 to 1e-2; the buffers matched within 5e-7.

**Subbands no copy reaches** (where the last, short copy is left out, `aac-sbr-patches.md`)
start empty in every frame and get only noise and sinusoids. Taking what the buffer held from
the frame before last instead missed by 0.5 of the peak within a few frames, in ranges 11 to 23
and 16 to 32 at a 24000 Hz core; empty, they matched within 5e-7.

**A narrower range:** after a header that moves the range's end down, the slots the last frame
reached past 32 still play its high band, old top subbands included, but from there on nothing
at or above the new end plays, though a gap's buffer may still hold the old range's: playing it
missed by 0.2 to 0.3 of the peak, and cutting the reached slots too missed by 0.2 to 0.3.
Ranges 11 to 29, 32 and 35 narrowed to 11 to 25 or 27, and widened from 25 to 29, all matched
within 4e-7.

**The noise table and the sinusoids** move on one slot for every slot the frame works out,
counted from the coded start in classes 2 and 3 and from slot 0 in classes 0 and 1 (as
`aac-sbr-noise.md` found for the table): a class 1 frame thus skips the slots its last frame
reached past 32. A sinusoid turns by its slot in that count, not by its slot in the frame:
with the frame's slot, a class 2 frame from slot 2 missed by 0.1.

## The pointer

With n envelopes, the pointer p marks a transient envelope and sets the middle noise border.
The table came from frames repeating one grid, searching every middle border and every
envelope for the transient; each case below matched within 1.1e-6 and the next best, other than
an equivalent middle border (below), missed by 0.04 or more:

| Class | p | Transient | Middle noise border |
| --- | --- | --- | --- |
| 0 | none | none | border n / 2 |
| 1, 3 | 0 | none | border n - 1 |
| 1, 3 | 1 to n + 1 | envelope n + 1 - p | border min(n + 1 - p, n - 1) |
| 2 | 0 | none | border 1 |
| 2 | 1 | none | border n - 1 |
| 2 | 2 to n + 1 | envelope p - 1 | border p - 1 |

A transient at envelope n is the next frame's first. A middle border at 0 leaves the first noise
envelope empty; at n, the second. ffmpeg refuses a pointer past n + 1 ("bs_pointer points to a
middle noise border outside the time borders table"). Where the middle border and the transient
fall on the same envelope, the border could be either side of it: the transient's envelope has
no noise either way.

**What a transient does** to its envelope, each part needed for the match:

- its copies take the energy the noise would take, as if Q were 0, except in envelope bands
  holding a sinusoid, which keep their Q; it adds no noise;
- the noise level it would have had, with its real Q, still enters the smoothing of the
  envelopes after it (as a stopped sinusoid's does, `aac-sbr-sinusoids.md`), and doesn't count
  in the limiter's boost;
- its gains aren't smoothed.

**Sinusoids** flagged in a frame start at its transient's envelope, unless the last frame's last
envelope held them already, in which case they run from the frame's first; with no transient,
they start at the first. A transient at envelope n so leaves the frame's newly flagged
sinusoids out altogether, and what the next frame keeps is what this frame's last envelope held.
*(later)* "Held them already" goes by subband, not band: a band counts as held when the last
frame placed a sinusoid in the subband this band places its own, its middle one, both counted
from each frame's range's first subband. It shows after a header that moves the range: by band
index, the test stream missed by 0.12.

## From frame to frame

- **Headers:** a header that changes only how gains are made (limiter bands, limiter gains,
  interpolation, smoothing) or only the step size changes nothing else: the noise table and the
  smoothing go on. One that changes the bands (start, stop, crossover, frequency scale, alter
  scale, noise bands) starts the noise table again (`aac-sbr-noise.md`), and the smoothing from
  its first envelope's levels if smoothing is on, its history otherwise kept (below); the
  sinusoids keep turning from where they were.
- **A frame without SBR data** gives the core alone and turns SBR off until a header comes
  (headerless frames after it decode as the core alone too): ffmpeg's output for three
  headerless SBR frames after one without SBR data was identical to the same stream without
  them. A refused frame turns SBR off the same way (`aac-sbr-syntax.md`).
- **Coming back:** the header that brings SBR back starts the noise table and the smoothing
  again as a header that changes the bands does, whatever it holds; the sinusoids keep
  turning. Frames without SBR keep where the last frame with SBR ended, unless a refused
  frame's grid since ended elsewhere (below), and leave the core's subbands in the slots past
  them, so a frame that comes back after one ending past 32 shows the core's subbands from its
  range's start to 32 there; they also stop a pending transient from carrying over.
- **Bytes that aren't SBR data** handed to the decoder, empty or of another extension type,
  count as a refused frame: the decoder takes them only through `sbr::Element`, as `Decoder`
  passes on fill elements of the SBR types alone.
- **A refused frame** right after a frame with SBR gives the core alone, except in its first six
  slots: where the last frame reached, its high band; in the rest, nothing from the range's
  start to 32. The frame after it counts from where the refused frame's grid ended.
- **A crossover that moves the range's start up** finds the subbands between the old and the new
  start empty in the first six slots, as copies' sources, even where the last frame reached
  *(later)*: holding the last frame's high band there missed by 0.075. Where the last frame
  reached, the output there still plays its high band, from its range's first subband up,
  whichever way the start moved; taking the core up to the new start missed by 0.015.
- **A refused frame while SBR is off** *(later)*, one with a header, still sets where the next
  frame starts counting from, as one right after SBR does: without it, by 0.063.
- **The buffers below the range** *(later)*: a frame's copies empty only the range's subbands
  of the slots it makes. Below its first subband the buffer keeps what an earlier frame of a
  lower start left, and a later gap shows it: emptying whole slots missed by 0.012.

## Smoothing's history *(later)*

`aac-sbr-adjust.md` measured the smoothing's weights over the four slots before; these rules say
which slots those are across frames. ffmpeg keeps each slot's gains and noise levels in an array
by place: with smoothing on, a frame's slot l at place 4 + l after four places of history,
written from the frame's first slot made; with it off, at place l, overwriting the history.
Either way the next frame's history is what sits in the four places past the frame's end. So:

- with smoothing on throughout, the history is the last four slots made, across frames reaching
  past 32 and gaps alike;
- turning smoothing on finds the four places past the last frame's end as the frames before
  left them: the last frame with smoothing on's slots 28 to 31 when the frames since ended at
  32, a frame ending at 38 with smoothing off's slots 32 to 35, zeros at the stream's start.
  Writing nothing with smoothing off missed by 0.15, the last four slots made always by 0.2
  to 0.4 in scratch streams;
- the history counts subbands from the range's first, and a header that changes the bands
  keeps it: starting it afresh missed by 0.064, counting subbands from 0 by 0.51;
- the first frame after such a header with smoothing on takes its first envelope's levels as
  history, as at the stream's start (`aac-sbr-noise.md`); with smoothing off that can't show.

**The boost where nothing is made:** a transient envelope in the stream's first six slots, which
the core doesn't reach yet, makes nothing, as its noise doesn't count (above). Its boost is then
at the top, 1.58489, not 1: with 1, its gains entering the history missed by 1.2e-3.

## What doesn't match

- *(2026-12-08, matched)* In 2 of the 1,000 random streams with header changes, frames
  without SBR data and refused frames, frames stepping across time right after one refused
  for a level below 0 differed by up to 1.0 of the peak. What a refused frame's values leave
  (above) explains them: the resolution was the part that showed there. All 1,000 now match
  within 1e-5, as do 100 random pairs coded apart, 100 coupled and 100 switching coupling
  with refused frames (one frame of these at 1.0e-5, the first frame of a stream, as before).
- Random streams that also move the range's start (crossovers and starts drawn per header)
  over grids of every class differ in 16 frames of 60 streams, every one a frame of class 2
  or 3 whose gap's output differs right after headers that narrowed and widened the range.
  A least-squares readout of ffmpeg's subbands in one such gap found noise in the subband just
  past a narrower range's end, drawn with that frame's table position and a level an earlier
  frame left: ffmpeg's buffers hold values one subband past the range that its output never
  plays until a wider frame's gap shows them. Writing that noise from a per-slot level helped
  that case and made the set worse (20 of 40), so it isn't followed. *(2026-12-08)* It isn't
  ffmpeg's vector code writing past the range: decoded with `-cpuflags 0`, which turns that
  code off, ffmpeg gives the same misses in 10 of the 11 streams of 60 that miss; the 11th
  missed by 1e-5 at most, which is rounding. The values are ffmpeg's arithmetic, not a step
  its vector code adds. The misses come only where a header has narrowed the range and a
  later frame of class 2 or 3 leaves a gap, so the rule behind them is still unknown.
- Inverse filtering (`bs_invf_mode` 1 to 3) wasn't decoded at this stage: with every band taken
  as mode 0, ffmpeg differed from the first frame with another mode on, by 0.08 to 0.2 of the
  peak in that frame and the next, decaying to 0.01 to 0.04 three frames later in one test.
  `aac-sbr-invf.md` measures it, and the decoder now follows it.

## What sbr_decode_measure.py printed

```
1.5 dB steps: level 127: ['envelope scalefactor overflow in dequant']
1.5 dB steps: level 128: ['env_facs_q 128 is invalid']
3 dB steps: level 63: ['envelope scalefactor overflow in dequant']
3 dB steps: level 64: ['envelope scalefactor overflow in dequant']
3 dB steps: level 127: []
3 dB steps: level 128: ['env_facs_q 128 is invalid']
noise floor 30: []
noise floor 31: ['noise_facs_q 31 is invalid']
noise floor -1: ['noise_facs_q 255 is invalid']
class 1, 4 envelopes, pointer 5: []
class 1, 4 envelopes, pointer 6: ['Invalid bitstream, bs_pointer points to a middle noise border outside the time borders table: 6', 'Invalid bitstream, bs_pointer points to a middle noise border outside the time borders table: 6']
class 2, 4 envelopes, pointer 5: []
class 2, 4 envelopes, pointer 6: ['Invalid bitstream, bs_pointer points to a middle noise border outside the time borders table: 6', 'Invalid bitstream, bs_pointer points to a middle noise border outside the time borders table: 6']
class 3, 5 envelopes, pointer 6: []
class 3, 5 envelopes, pointer 7: ['Invalid bitstream, bs_pointer points to a middle noise border outside the time borders table: 7', 'Invalid bitstream, bs_pointer points to a middle noise border outside the time borders table: 7']
mono: 13 frames, 1 channel(s), peak 2.75, ffmpeg said ['No quantized data read for sbr_dequant.', 'env_facs_q 255 is invalid']
pair: 3 frames, 2 channel(s), peak 0.459, ffmpeg said []
coupled: 3 frames, 2 channel(s), peak 0.465, ffmpeg said []
ranges: 9 frames, 1 channel(s), peak 0.487, ffmpeg said []
transitions: 23 frames, 1 channel(s), peak 4.25, ffmpeg said ['No quantized data read for sbr_dequant.', '    Last message repeated 1 times', 'env_facs_q 255 is invalid', 'noise_facs_q 31 is invalid']
overflow: 4 frames, 1 channel(s), peak 0.0231, ffmpeg said ['envelope scalefactor overflow in dequant', '    Last message repeated 11 times']
overflow-pair: 4 frames, 2 channel(s), peak 0.0326, ffmpeg said ['envelope scalefactor overflow in dequant', '    Last message repeated 11 times']
```
