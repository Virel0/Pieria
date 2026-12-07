# Parametric stereo's decorrelation, as observed

Parametric stereo (`aac-ps-syntax.md`) makes its two channels from the mono SBR output and a
decorrelated copy of it, mixed per parameter band by IID and ICC. This file records how
ffmpeg 9.0.2 (`-c:a aac`) makes that copy from the hybrid bands (`aac-ps-hybrid.md`) and the
whole QMF subbands, and the transient gain that scales it. Parametric stereo is defined only by
the paid ISO/IEC 14496-3, which wasn't read, nor any transcription of it or any decoder's
source. The model that wrote this had met descriptions of such decorrelators in its training
(all-pass links, fractional delays, a transient detector) and used them only to choose what to
try; every number here is a fit to ffmpeg's output.

`crates/pieria-aac/src/tables/ps_decorrelate_measure.py` makes every measurement below but
three checked once by hand (marked so), and writes `ps_decorrelate.rs` and the decorrelation
tests' files. It takes about 100 seconds; a
second run wrote the same files and printed the same.

## Seeing the copy alone

With ICC at its last value (index 7) in every band and IID off, the left channel is the
negative of the right to within 3.2e-7 of the peak, and the left channel is the synthesis of
the decorrelated subbands alone: the mixing puts all of the copy and none of the mono signal in
each channel. With ICC at its first value everywhere the output is the mono output, sample for
sample. So with ICC 7 in one band and 0 in the rest, the output less the mono output is,
in that band's hybrid bands and subbands alone, the copy less the mono signal: every other band
cancels. Every measurement below isolates one band this way.

## The method

A core line that holds the same value every frame decodes to a pure tone: the halves of two
frames' windows overlap a quarter turn apart and their squares sum to one. A tone keeps each
band's power steady, so the transient gain stays at 1 and every hybrid band and subband is a
fixed filter. With the core repeating every frame, one frame of the output is one repeat, and
the bin of the tone's frequency gives each filter at that frequency: a subband sequence that
repeats every 32 slots carries 32 frequencies, and a tone at bin j of a frame's 2,048 samples
sits at frequency j of 32 in every subband's sequence. The output is the real part of the
synthesis bank's complex output, so bin j holds half the complex output's bin j and half the
conjugate of its bin -j; the image sits at -j in each sequence. The script reads the core's
subbands with the analysis bank (`aac-sbr-qmf.md`) from ffmpeg's decode of the same frames
without SBR, at a 16000 Hz core whose SBR starts at subband 32, so subbands 0 to 31 are the
core's own.

A first look fitted long free filters per subband on Pieria's own subbands; that is ill-posed,
since the real output can't tell a subband's share from its neighbour's image, and isn't used.

## The chain

Each hybrid band and each whole subband up to 22 runs through one chain: a delay of 2 slots
turned by a fixed angle, then three all-pass links. A link of delay m takes w(n) = v(n) + a q
w(n - m) and gives q w(n - m) - a w(n), with q a turn and a a real coefficient. The turns
follow the frequency at the channel's centre x, counted in subbands (a whole subband k's centre
is k + 0.5): each is -pi f x for a factor f of its own. As fitted over 120 tones in subbands 3
to 22 (largest misfit 1.8e-7 of the tone's mono bin):

| Part | Delay (slots) | Turn factor f | Coefficient in the lowest whole subband |
|---|---|---|---|
| Delay | 2 | 0.3899999858 | - |
| Link 1 | 3 | 0.4300000069 | 0.6514390628 |
| Link 2 | 4 | 0.7500000001 | 0.5647181386 |
| Link 3 | 5 | 0.3470000028 | 0.4895416531 |

- **Coefficients fall with frequency.** In whole subband k each coefficient is the value above
  times 1 - 0.0500000009 (k - K), where K is the lowest whole subband: 3 in the 10- and
  20-band setups, 5 in the 34-band ones. Counting from 3 in the 34-band setups misses by 0.37.
  Hybrid bands take the coefficients unscaled: their centres below fit with them.
- **Values the fits land on.** The turn factors sit within 2e-8 of 0.39, 0.43, 0.75 and 0.347,
  the slope within 1e-9 of 0.05, and the coefficients within 1e-7 of e^(-m/7) for a link of m
  slots. The table holds the fitted numbers.
- **Alternatives miss by far more.** Refitted with a delay of 1 or 3 slots, or links of 2/3/4,
  4/5/6 or 3/5/4 slots, every chain misses by 2.0 of the mono bin.
- **Found per subband first.** Subbands 3 to 8, each its band's only one, fitted alone from
  random starts with free turns and coefficients, give the same chain to 2e-7; the turns step by
  the factors above from subband to subband, and sit within 3e-7 of -pi f (k + 0.5).

## Hybrid bands' centres

A hybrid band's centre x, in 24ths of a subband, the script choosing each from -1 to +2 subbands
around its own, every band's misfit 4.2e-7 at most:

| Split | Subband | Centres of hybrid bands 0, 1, ... |
|---|---|---|
| 10 and 20 bands | 0 | 3, 9, 15, 21, 21, 15, -9, -3 |
| 10 and 20 bands | 1 | 42, 30 |
| 10 and 20 bands | 2 | 54, 66 |
| 34 bands | 0 | 2, 6, 10, 14, 18, 22, 26, 30, 34, -10, -6, -2 |
| 34 bands | 1 | 51, 57, 15, 21, 27, 33, 39, 45 |
| 34 bands | 2 | 54, 66, 78, 42 |
| 34 bands | 3 | 102, 66, 78, 90 |
| 34 bands | 4 | 102, 114, 126, 90 |

In the 10- and 20-band split, subband 0's hybrid bands 2 and 5 share a band and a centre, and
so do 3 and 4: the decoder treats each pair as one signal, their sum (see the transient gain).

## The 8-band prototype's tap 4

In the 10- and 20-band split, subband 0's hybrid bands 0 and 7, and 1 and 6, follow one band
but have different centres, so their filters differ and the prototype's tap 4 no longer cancels
(`aac-ps-hybrid.md`). Fitted on those bands' tones it is 0.0454686673 (misfit 1.0e-7; with 0,
1.6e-1).

## Above the chain

- **Subbands 23 to 34** are delayed by 14 slots, unturned (misfit 2.7e-5 over subbands 23 to 31;
  the next best delay misses by 1.4).
- **Subbands 35 to 63** are delayed by 1 slot. SBR's own subbands are filled from a core of
  random lines, the same every frame, so the transient gain moves a little and the readings
  hold to about 1e-1 of a bin; a wrong delay misses by 1.8.
- **The edges are subbands, not bands.** In the 34-band setups band 27 holds subbands 21 to 23:
  the chain ending at subband 22 misfits 1.6e-7, at 21 or 23 by 2.0. Band 31 holds 33 to 36,
  and 33 and 34 take 14 slots while 35 and 36 take 1.

## The transient gain

Per parameter band, from the power p(n) of the band's hybrid bands and subbands before their
filters, each slot: a peak that decays by d per slot, peak(n) = max(d peak(n - 1), p(n)); the
peak's excess over the power, smoothed, e(n) = e(n - 1) + s (peak(n) - p(n) - e(n - 1)); the
power, smoothed, q(n) = q(n - 1) + s (p(n) - q(n - 1)); and the gain q(n) / (r e(n)) where r
e(n) > q(n), else 1, all from 0 at the stream's start. The gain scales the chain's output in the
same slot. Fitted on one subband's band (subband 8, band 13 of the 20-band setups) under a core
whose loudness steps from frame to frame, misfit 4.2e-7 of the peak:

- d = 0.7659283403 (within 2e-9 of e^(-4/15)), s = 0.2500000624, r = 1.4999995652.
- Without the gain the misfit is 0.36; applied to the chain's input instead, 0.36.
- **Which bands.** The 10-band setups track transients in the 20 bands' grid (misfit 3.3e-7,
  against 1.2e-1 for the 10 bands' own); the 34-band setups in their own 34 bands (4.0e-7,
  against 2.0e-1 for the 20 bands'). A pair of hybrid bands treated as one counts the power of
  their sum (5.7e-7, against 5.3e-2 for the sum of their powers).

## Time

Like the hybrid bands, the decorrelator adds no delay of its own to the stream: its frame n uses
subbands up to frame n + 1's sixth slot through the hybrid filters. The first two frames of a
stream differ from this model by up to 0.16 of the peak in the streams measured by hand;
frames from the third on match. The start was not measured: the mixing of the next stage interpolates from
the frame before, and the start likely belongs to it. The last frame of a stream lacks its
lookahead and is left out too.

No SBR header ffmpeg accepts starts SBR below subband 5 (5 at 48000 and 44100 Hz cores, by the
band rules of `aac-sbr-bands.md`, searched by hand), so the split subbands are always the
core's.

## Against AudioToolbox

Checked by hand: AudioToolbox's left channel for the three test streams, 962 samples earlier as
for SBR, differs
from ffmpeg's by 7.6e-3 of a peak of 2.2e-2 (10 and 20 bands) and 9.9e-3 (34 bands), and its
left and right don't cancel (1.3e-2). Pieria follows ffmpeg (`docs/decisions/aac-ps-decorrelate.md`).

## The tests

`ps::decorrelate`'s tests rebuild ffmpeg's left channel of ICC-7 streams in the 10-, 20- and
34-band setups from Pieria's own mono SBR decode, through the hybrid split, the decorrelator,
the join and the synthesis bank. The streams' core is 16000 Hz with random lines drawn per
frame at stepping loudness, and SBR reaches subband 63, so every kind of channel and the
transient gain take part. Frames 2 to 4 are within 3.6e-7 of ffmpeg's peak in each; with tap 4
at 0, the 10- and 20-band streams miss by 5.5e-3.

## What ps_decorrelate_measure.py printed

```
ICC 0 everywhere against no parametric stereo: 0.0e+00 of the peak
ICC 7 everywhere: left plus right 3.2e-07 of the left's peak
subband 3 alone: misfit 1.2e-07, coefficients 0.6514 0.5647 0.4895
subband 4 alone: misfit 4.1e-08, coefficients 0.6189 0.5365 0.4651
subband 5 alone: misfit 1.1e-07, coefficients 0.5863 0.5082 0.4406
subband 6 alone: misfit 4.6e-08, coefficients 0.5537 0.4800 0.4161
subband 7 alone: misfit 8.7e-08, coefficients 0.5212 0.4518 0.3916
subband 8 alone: misfit 1.3e-07, coefficients 0.4886 0.4235 0.3672
turn 0: 0.3900 pi per subband, 2.0e-07 from -pi f (k + 0.5)
turn 1: 0.4300 pi per subband, 9.2e-08 from -pi f (k + 0.5)
turn 2: 0.7500 pi per subband, 2.9e-07 from -pi f (k + 0.5)
turn 3: 0.3470 pi per subband, 2.9e-08 from -pi f (k + 0.5)
all subbands 3 to 22, 120 tones: misfit 1.8e-07; f0 0.3899999858, f3 0.4300000069, f4 0.7500000001, f5 0.3470000028, A3 0.6514390628, A4 0.5647181386, A5 0.4895416531, slope 0.0500000009
34 bands, subbands 6 to 22, coefficients counted from subband 5: misfit 1.5e-07
34 bands, subbands 6 to 22, coefficients counted from subband 3: misfit 3.7e-01
a delay of 1, links of 3/4/5 slots, refitted: misfit 2.0e+00
a delay of 3, links of 3/4/5 slots, refitted: misfit 2.0e+00
a delay of 2, links of 2/3/4 slots, refitted: misfit 2.0e+00
a delay of 2, links of 4/5/6 slots, refitted: misfit 2.0e+00
a delay of 2, links of 3/5/4 slots, refitted: misfit 2.0e+00
subbands 23 to 31: a delay of 14 slots, misfit 2.7e-05; next best 22, 1.4e+00
34 bands, subbands 21 to 23, the chain ending at subband 21: misfit 2.0e+00
34 bands, subbands 21 to 23, the chain ending at subband 22: misfit 1.6e-07
34 bands, subbands 21 to 23, the chain ending at subband 23: misfit 2.0e+00
subband 30: a delay of 14 slots, misfit 9.5e-02; next best 13, 1.8e+00
subband 33: a delay of 14 slots, misfit 7.2e-02; next best 29, 1.8e+00
subband 34: a delay of 14 slots, misfit 3.9e-02; next best 31, 1.8e+00
subband 35: a delay of 1 slots, misfit 3.8e-02; next best 16, 1.8e+00
subband 36: a delay of 1 slots, misfit 9.4e-02; next best 0, 1.8e+00
subband 40: a delay of 1 slots, misfit 9.4e-02; next best 0, 1.8e+00
subband 41: a delay of 1 slots, misfit 9.1e-02; next best 0, 1.8e+00
subband 63: a delay of 1 slots, misfit 2.0e-03; next best 2, 1.8e+00
subbands 30 to 34 delay 14 slots, 35 to 63 delay 1
20 bands, band 0: subband 0's 0 at 3/24, subband 0's 7 at -3/24, misfit 1.0e-07
20 bands, band 1: subband 0's 1 at 9/24, subband 0's 6 at -9/24, misfit 8.2e-08
20 bands, band 2: subband 0's 2 at 15/24, subband 0's 5 at 15/24, misfit 1.2e-07
20 bands, band 3: subband 0's 3 at 21/24, subband 0's 4 at 21/24, misfit 1.0e-07
20 bands, band 4: subband 1's 1 at 30/24, misfit 1.9e-07
20 bands, band 5: subband 1's 0 at 42/24, misfit 1.4e-07
20 bands, band 6: subband 2's 0 at 54/24, misfit 1.3e-07
20 bands, band 7: subband 2's 1 at 66/24, misfit 1.2e-07
8-band prototype's tap 4: 0.0454686673, misfit 1.0e-07 (at 0: 1.6e-01)
34 bands, band 0: subband 0's 0 at 2/24, subband 0's 11 at -2/24, misfit 6.2e-08
34 bands, band 1: subband 0's 1 at 6/24, subband 0's 10 at -6/24, misfit 1.4e-07
34 bands, band 2: subband 0's 2 at 10/24, subband 0's 9 at -10/24, misfit 1.3e-07
34 bands, band 3: subband 0's 3 at 14/24, misfit 2.8e-07
34 bands, band 4: subband 0's 4 at 18/24, subband 1's 2 at 15/24, misfit 1.8e-07
34 bands, band 5: subband 0's 5 at 22/24, subband 1's 3 at 21/24, misfit 2.4e-07
34 bands, band 6: subband 0's 6 at 26/24, subband 0's 7 at 30/24, subband 1's 4 at 27/24, misfit 1.4e-07
34 bands, band 7: subband 0's 8 at 34/24, subband 1's 5 at 33/24, misfit 1.2e-07
34 bands, band 8: subband 1's 6 at 39/24, misfit 1.3e-07
34 bands, band 9: subband 1's 7 at 45/24, subband 2's 3 at 42/24, misfit 1.7e-07
34 bands, band 10: subband 1's 0 at 51/24, subband 1's 1 at 57/24, subband 2's 0 at 54/24, misfit 1.3e-07
34 bands, band 11: subband 2's 1 at 66/24, subband 3's 1 at 66/24, misfit 1.8e-07
34 bands, band 12: subband 2's 2 at 78/24, subband 3's 2 at 78/24, misfit 8.1e-08
34 bands, band 13: subband 3's 3 at 90/24, subband 4's 3 at 90/24, misfit 1.8e-07
34 bands, band 14: subband 3's 0 at 102/24, subband 4's 0 at 102/24, misfit 1.4e-07
34 bands, band 15: subband 4's 1 at 114/24, misfit 1.3e-07
34 bands, band 16: subband 4's 2 at 126/24, misfit 1.8e-07
transients: with no gain, misfit 3.6e-01
transients: decay 0.7659283403, smoothing 0.2500000624, ratio 1.4999995652, misfit 4.2e-07
the gain applied before the filter instead: misfit 3.6e-01
20 bands, band 3's two hybrid bands, power summed first: misfit 5.7e-07
20 bands, band 3's two hybrid bands, power each alone: misfit 5.3e-02
10 bands, band 7 (subbands 9 to 13), power in the 20 bands' groups: misfit 3.3e-07
10 bands, band 7 (subbands 9 to 13), power in the 10 bands' group: misfit 1.2e-01
34 bands, band 23 (subbands 13 and 14), power in the 34 bands' group: misfit 4.0e-07
34 bands, band 23 (subbands 13 and 14), power in the 20 bands' groups: misfit 2.0e-01
10 bands: left plus right at most 1.7e-07 of the left's peak
20 bands: left plus right at most 1.7e-07 of the left's peak
34 bands: left plus right at most 1.8e-07 of the left's peak
wrote ps_decorrelate.rs and the test files
```
