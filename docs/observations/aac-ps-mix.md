# Parametric stereo's mixing, as observed

Parametric stereo (`aac-ps-syntax.md`) makes two channels from the mono SBR output and a
decorrelated copy of it (`aac-ps-decorrelate.md`), mixed per parameter band by IID, ICC, IPD and
OPD, in the hybrid bands of `aac-ps-hybrid.md` and the whole subbands above them. This file
records how ffmpeg 9.0.2 (`-c:a aac`) mixes them, how the mix moves from envelope to envelope
and frame to frame, and what it carries when the band grid changes. Parametric stereo is defined
only by the paid ISO/IEC 14496-3, which wasn't read, nor any transcription of it or any
decoder's source. The model that wrote this had met descriptions of such mixing in its training
(rotation angles, interpolation, phase smoothing) and used them only to choose what to try;
every number here is a fit to ffmpeg's output.

`crates/pieria-aac/src/tables/ps_mix_measure.py` makes the measurements below and writes
`ps_mix.rs` and the mixing tests' files. It takes about a minute; a second run wrote the same
files and printed the same. A scratch model on Pieria's own subbands (numpy, not in the repo)
found the rules first; the script re-reads each from ffmpeg alone.

## The method

Two readouts:

- **Mixes from whole channels.** With every band at one IID and ICC value and the values the
  same in every frame, each channel is a fixed mix of the mono output m (the same frames without
  parametric stereo) and the decorrelated output d (the left channel with ICC at its last value
  and IID off): two least-squares weights per channel, a m + b d, fit to 3.8e-7 of the peak.
- **Slots from the core.** With SBR starting at subband 32 at its least energy, the output's
  subbands 0 to 31 are the core's, which the analysis bank reads from ffmpeg's decode of the
  core alone (`aac-sbr-qmf.md`). A channel less a reference channel (the mono output, or the
  same stream with one parameter changed) is then a sum of the core's slots through the
  synthesis bank, each slot weighted by what the mixing did there. Least squares over the slots
  reads the weights: per slot, per band, or per hybrid band.

## The mix of a band

Each channel of a band is `a m + b d`, with a and b real until IPD and OPD turn them. They
depend on the IID value's level and the ICC value, in two families by the ICC mode:

- **Family by ICC mode.** ICC modes 0 to 2 use one set of mixes, 3 to 5 another; the IID mode
  doesn't choose. With IID at 0, the first family gives the left channel `cos(t) m + sin(t) d`
  and the right `cos(t) m - sin(t) d`, cos(t) being the ICC level of `aac-ps-syntax.md`
  (ICC 7: left d, right -d). The second family gives the same for ICC 1 to 4 with the
  decorrelated share's sign swapped; ICC 5, 6 and 7 all give the left channel
  `0.7245688 m - 0.6892025 d`.
- **ICC off.** A header without ICC makes every ICC value 0, whose mix is the same in both
  families: the channels are IID's gains.
- **IID by level.** A coarse and a fine IID value of the same level (0, 2, 4, 10 and 25 dB)
  give the same mix to the last digit. With ICC 0 the channels are the gains of
  `aac-ps-hybrid.md`.

The script measures all 736 pairs (15 coarse and 31 fine IID values, 8 ICC values, two
families) and `ps_mix.rs` holds them as measured, four numbers each.

## The grid

Values of different band counts mix on one grid: 34 bands if IID or ICC, coded in the header,
has 34; else 20. A mode turned off in the header doesn't count; with both off, the grid stays
(below). 10-band values sit on the 20
bands by halves (band b takes value b/2). 20-band values sit on the 34 bands by the table the
script reads: each 34-band band takes one 20-band value, except bands 1 and 4, which take the
mean of 20-bands 0 and 1, and 2 and 3, truncated toward zero (a 7 in band 0 gives 3 there, a -7
gives -3). IPD and OPD take the same maps from the phase band count of the IID mode in force
(5, 11 or 17, the last IID mode a header coded), not of the mode they were read with, and are 0
past that count; they turn the first 11 bands of the 20-band grid and 17 of the 34. Rows kept
from an earlier mode are read in the new one's layout: 11 values read under IID mode 1, kept by
a header of IID mode 2 without the extension, sit as 34-band phase bands 0 to 10, and bands 11
to 16 hold what the rows held there; 5 values read under IID mode 0, kept under IID mode 1, sit
as 20-band phase bands 0 to 4. When IID is off after a 34-band IID mode, its 17 phase values sit on the 20-band grid
by the weights below, truncated: `20-band 0 = (2 v0 + v1) / 3`, then as listed.

## From envelope to envelope

Within an envelope the mix moves linearly, slot by slot, from the last envelope's mix to its
own, which it reaches at the envelope's last slot: slot s of an envelope of slots f to l has
`previous + (target - previous) (s - f + 1) / (l - f + 1)`.

- **Envelope slots.** A frame of n envelopes without coded borders gives envelope e the slots
  `32 e / n` to `32 (e + 1) / n - 1`. Coded borders give each envelope the slots after the last
  one's border up to its own; an appended envelope runs to slot 31; an envelope whose border
  equals the last one's has no slots, and the next envelope starts from its mix. A frame of no
  envelopes holds one over the whole frame.
- **The stream's start.** The first mix starts from 0: the first frame fades in from silence.
  This is what the decorrelation tests' first two frames missed (`aac-ps-decorrelate.md`).
- **What moves.** The mixes move as complex numbers, after IPD and OPD turned them: a turned mix
  passes nearer 0 on the way.

The script's readout of IID alone over five frames (class 0 with one and two envelopes, coded
borders 9, 9 and 20, a frame of no envelopes, a coded border of 31) reads each slot's gain within
8.0e-5 of this; the same one slot later misses by 8.9e-2, a start from a gain of 1 by 0.56.

## IPD and OPD

Each band's IPD and OPD, in eighths of a turn, become unit phasors, each smoothed with the last
two envelopes' phasors of the band by weights 4, 2 and 1, then scaled back to unit length. The
left channel's shares turn by the smoothed OPD, the right's by OPD less IPD. The smoothing runs
per envelope: appended envelopes and the envelope a frame of none holds count. It starts from
phase 0.

- **Read:** an OPD step from 0 to 2 turns the left channel by 1.180669, then 1.789726, then 2
  eighths at the ends of the frames after it; solved for the weights: 4.000000, 2.000002 and 1.
- **Hybrid bands from the conjugate.** Some hybrid bands start each envelope from the conjugate
  of the last mix and move to the new mix itself: subband 0's hybrid bands 6 and 7 in the 10-
  and 20-band split; hybrid bands 9 to 13 in the 34-band split (subband 0's last three and
  subband 1's first two). With IPD steady, each of those turns from the conjugate to the mix in
  every frame. The script picks them from every hybrid band of the phase bands by fit: 3.5e-7
  and 4.2e-7 of the peak with them, 8.9e-3 and 2.8e-2 without.
- **Turned off.** After an IPD/OPD flag of 0 the mixing drops the imaginary parts: the mixes'
  real parts are written, the turned imaginary parts stay in the rows, unused, and the phasors'
  history holds still. Frames whose header has no extension change neither: with IPD and OPD
  on they keep turning with the rows they hold, the history moving on; with them off they stay
  off. The stream starts with IPD and OPD off.
- **Rows.** ffmpeg keeps a mix per envelope row (up to 5) and writes only the real parts of a
  band that IPD and OPD don't turn: after the 34-band grid, the 20-band grid's bands 11 to 16
  keep the imaginary parts their row had last.

## When the grid changes

A header that moves the grid between 20 and 34 bands restarts the decorrelator (its filters
and transient gains) and the phasors' history, and carries the last mixes to the new grid:

- **20 to 34:** each 34-band band takes its 20-band band's mix; bands 1 and 4 the mean of
  20-bands 0 and 1, and 2 and 3.
- **34 to 20:** 20-band 0 takes `(2 m0 + m1) / 3`, band 1 `(m1 + 2 m2) / 3`, band 2
  `(2 m3 + m4) / 3`, band 3 `(m4 + 2 m5) / 3`, bands 6, 7 and 10 to 13 one band each (10, 11,
  16 to 19), band 18 the mean of 28 to 31, the others the mean of two.

The script reads these shares from IID 7 in one band of the old grid and the first frame of the
new one, to within 3e-6 of the twelfths `ps_mix.rs` holds them in. 34-bands 31 to 33 and 20-band
19 hold no core subband in these streams, so the script can't read them; their sources (20-band
18, 19, 19; 34-bands 32 and 33 halved) are the scratch fit's on Pieria's own subbands, and the
tests check them. A change between 10 and 20 bands keeps the grid and changes nothing of this.

*(2026-12-08)* Crafted streams of refused frames with their own header (`aac-ps-decode.md`)
showed what counts as a move and what ffmpeg does when its count and the grid mixed part:

- **A header with IID and ICC both off** keeps the grid it found. Taking the 20-band grid
  there, after 34 bands, missed by up to 0.5.
- **A move is counted between frames read whole,** mixed or not: the frames ffmpeg reads and
  refuses after a refusal, and those refused for reading past their extension, count. A frame
  moves when its grid differs from the last frame read whole's.
- **A move counted where the grid mixed doesn't change** (frames read on 34 bands after a
  refused header, then a header back on 20) still carries the last mixes, from the grid ffmpeg
  believes they're on, and restarts the decorrelator and the history. Not carrying them missed
  by 0.3 to 0.5.
- **A grid change with no move counted** (frames read on 34 bands after a refused header, then a
  header that stays on 34) neither carries the mixes nor restarts anything: the mixes are read
  in the new grid's bands as they are, and the decorrelator carries on in the other split.
  Each of its channels (`aac-ps-decorrelate.md`) takes the state of the channel in the same
  place in the other split's list, in the order ffmpeg keeps them: the 34-band split's hybrid
  bands as they are, the 20-band split's as hybrid bands 6, 7, 0, 1, 2 (with 5), 3 (with 4),
  9, 8, 10, 11, then the whole subbands upward. Each all-pass link's state is kept as
  `(1 - a^2)` times the state Pieria's links hold, a being the link's coefficient, so a link
  of another coefficient reads it scaled by `(1 - a_old^2) / (1 - a_new^2)`. The transient
  gains' state stays by parameter band. Restarting the decorrelator missed by up to 0.2, and
  taking the state by place in the hybrid bands' own order by up to 0.07. Over four scratch
  streams the squared error of three frames, as a share of the peak squared, was 4.3 with a
  restart, 0.27 by place, 0.21 with ffmpeg's order alone, 0.09 with the scaling alone, and
  2.4e-10 with both: every frame within 7e-7.

## Refused frames

A frame ffmpeg refuses, and the frames after it until a header, pass the mono output to both
channels and change none of the mixes, the rows, the history and the decorrelator: they stay as
they were. What they do change, the envelope count later frames start from and the IPD and OPD
flag, is in `aac-ps-decode.md`. The hybrid filters' 6 slots before the next frame mixed are the last 6 slots of the last
frame mixed, not of the frames between.

## What isn't covered

- **Frames without parametric stereo data** (SBR data without the extension) between frames
  that have it, and **a refused frame while IPD and OPD are off,** then a header that turns
  them on (a 9e-2 miss here): both are measured in `aac-ps-decode.md`, where each frame's
  mixes start from the envelope row ffmpeg starts them from.
- **AudioToolbox** wasn't compared.

## The tests

`ps::mix`'s tests rebuild both of ffmpeg's channels from Pieria's own mono SBR decode, from the
first frame, for three plans of 12 frames written by the script: 20, 10 and 34 bands, coarse and
fine IID, both ICC families, coded borders with an appended envelope and one of no slots, a frame
of no envelopes, IPD and OPD read, off and kept, a refused frame and one after it, changes
between the grids both ways, IID off after 34 IID bands, headers without the extension while
IPD and OPD are on (kept rows moving from 20 to 34 IID bands and from 10 to 20), and ICC off in
coarse and fine IID. Every frame is within 4.8e-7 of
ffmpeg's peak; the files hold every fourth sample.

## What ps_mix_measure.py printed

```
ICC 7 everywhere, IID off: left plus right 2.2e-07 of the left's peak
mixes: 736 pairs, largest misfit 3.8e-07 of the channel's peak
coarse and fine values of the same level: mixes differ by 0.0e+00
ICC 0 at IID 0, family A: left (1.0000000, -0.0000000), family B: left (1.0000000, -0.0000000)
ICC 1 at IID 0, family A: left (0.9841240, 0.1774824), family B: left (0.9841239, -0.1774824)
ICC 2 at IID 0, family A: left (0.9594738, 0.2817978), family B: left (0.9594738, -0.2817977)
ICC 3 at IID 0, family A: left (0.8946843, 0.4466990), family B: left (0.8946843, -0.4466990)
ICC 4 at IID 0, family A: left (0.8269341, 0.5622988), family B: left (0.8269341, -0.5622988)
ICC 5 at IID 0, family A: left (0.7071068, 0.7071068), family B: left (0.7245688, -0.6892025)
ICC 6 at IID 0, family A: left (0.4533212, 0.8913473), family B: left (0.7245688, -0.6892025)
ICC 7 at IID 0, family A: left (0.0000000, 1.0000000), family B: left (0.7245688, -0.6892025)
OPD 0 then 2: frame 4 ends at 1.000000, turned 1.180669 eighths
OPD 0 then 2: frame 5 ends at 1.000000, turned 1.789726 eighths
OPD 0 then 2: frame 6 ends at 1.000001, turned 2.000000 eighths
OPD 0 then 2: frame 7 ends at 1.000000, turned 2.000000 eighths
OPD 0 then 2: frame 8 ends at 1.000000, turned 2.000000 eighths
smoothing weights (current, last, the one before): 4.000000 2.000002 1.000000, misfit 1.8e-05
IID alone, 147 slots read (misfit 6.3e-04): linear steps reaching each value at its last slot: largest difference 8.0e-05
IID alone, 147 slots read (misfit 6.3e-04): the same, one slot later: largest difference 8.9e-02
IID alone, 147 slots read (misfit 6.3e-04): starting from a gain of 1 instead of 0: largest difference 5.6e-01
20-band IID values on the 34-band grid (34-band: 20-bands and the value a 7 in each gives):
  0: 0 -> 7, worst 9.0e-08
  1: 0 -> 3, 1 -> 3, worst 5.2e-08
  2: 1 -> 7, worst 8.7e-09
  3: 2 -> 7, worst 2.4e-08
  4: 2 -> 3, 3 -> 3, worst 5.0e-08
  5: 3 -> 7, worst 1.1e-07
  6: 4 -> 7, worst 7.4e-08
  7: 4 -> 7, worst 3.3e-08
  8: 5 -> 7, worst 2.5e-09
  9: 5 -> 7, worst 2.1e-08
  10: 6 -> 7, worst 5.6e-09
  11: 7 -> 7, worst 9.6e-09
  12: 8 -> 7, worst 1.3e-08
  13: 8 -> 7, worst 8.2e-09
  14: 9 -> 7, worst 4.7e-10
  15: 9 -> 7, worst 1.8e-08
  16: 10 -> 7, worst 1.9e-08
  17: 11 -> 7, worst 7.9e-09
  18: 12 -> 7, worst 2.3e-09
  19: 13 -> 7, worst 3.5e-08
  20: 14 -> 7, worst 4.5e-09
  21: 14 -> 7, worst 2.4e-09
  22: 15 -> 7, worst 1.0e-08
  23: 15 -> 7, worst 3.1e-09
  24: 16 -> 7, worst 1.6e-08
  25: 16 -> 7, worst 9.5e-09
  26: 17 -> 7, worst 2.0e-09
  27: 17 -> 7, worst 6.2e-09
  28: 18 -> 7, worst 1.4e-07
  29: 18 -> 7, worst 7.3e-08
  30: 18 -> 7, worst 6.5e-07
a -7 in 20-band 0: 34-bands 0 -> -7, 1 -> -3
mixes carried from the 20-band grid to the 34-band one (band: old bands and shares):
  0: 0 x 0.999998
  1: 0 x 0.500002, 1 x 0.500002
  2: 1 x 0.999999
  3: 2 x 0.999998
  4: 2 x 0.500002, 3 x 0.500001
  5: 3 x 1.000000
  6: 4 x 0.999999
  7: 4 x 0.999999
  8: 5 x 0.999999
  9: 5 x 0.999999
  10: 6 x 0.999999
  11: 7 x 0.999999
  12: 8 x 0.999999
  13: 8 x 0.999999
  14: 9 x 0.999999
  15: 9 x 0.999999
  16: 10 x 0.999999
  17: 11 x 0.999999
  18: 12 x 0.999998
  19: 13 x 0.999999
  20: 14 x 0.999999
  21: 14 x 0.999999
  22: 15 x 0.999999
  23: 15 x 0.999999
  24: 16 x 0.999999
  25: 16 x 0.999999
  26: 17 x 0.999999
  27: 17 x 0.999999
  28: 18 x 0.999999
  29: 18 x 0.999999
  30: 18 x 1.000001
mixes carried from the 34-band grid to the 20-band one (band: old bands and shares):
  0: 0 x 0.666668, 1 x 0.333332
  1: 1 x 0.333333, 2 x 0.666667
  2: 3 x 0.666668, 4 x 0.333332
  3: 4 x 0.333332, 5 x 0.666668
  4: 6 x 0.500002, 7 x 0.500002
  5: 8 x 0.500002, 9 x 0.500002
  6: 10 x 0.999999
  7: 11 x 0.999999
  8: 12 x 0.500002, 13 x 0.500002
  9: 14 x 0.500003, 15 x 0.500003
  10: 16 x 0.999999
  11: 17 x 0.999999
  12: 18 x 0.999998
  13: 19 x 0.999999
  14: 20 x 0.500001, 21 x 0.500001
  15: 22 x 0.500002, 23 x 0.500002
  16: 24 x 0.500002, 25 x 0.500002
  17: 26 x 0.500002, 27 x 0.500002
  18: 28 x 0.249998, 29 x 0.249998, 30 x 0.249998, 31 x 0.249998
20 bands, IPD 3 everywhere: no hybrid band from the conjugate, misfit 8.9e-03
20 bands: hybrid bands [6, 7] from the conjugate, misfit 3.5e-07
34 bands, IPD 3 everywhere: no hybrid band from the conjugate, misfit 2.8e-02
34 bands: hybrid bands [9, 10, 11, 12, 13] from the conjugate, misfit 4.2e-07
IPD 5 in raw band 1: 20-band 0 turned 1.000, 20-band 1 turned 1.000 (misfit 4.1e-06)
IPD 5 in raw band 4: 20-band 2 turned 1.000, 20-band 3 turned 1.000 (misfit 2.8e-06)
IPD 5 in raw band 12: 20-band 8 turned 2.000 (misfit 1.3e-06)
IPD 5 in raw band 16: 20-band 10 turned -3.000 (misfit 9.1e-07)
test plan a: 12 frames, peak 0.103
test plan b: 12 frames, peak 0.115
test plan c: 12 frames, peak 0.106
wrote ps_mix.rs and the test files
```
