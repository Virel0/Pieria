# Parametric stereo's hybrid bands, as observed

Parametric stereo (`aac-ps-syntax.md`) works on the mono SBR output's 64 QMF subbands
(`aac-sbr-qmf.md`), but its lowest parameter bands are narrower than a subband: in the 20-band
setups, bands 0 to 3 all sit in subband 0. This file records how ffmpeg 9.0.2 (`-c:a aac`)
splits the lowest subbands into hybrid bands, joins them again, and which parameter band each
hybrid band and every other subband follows. Parametric stereo is defined only by the paid
ISO/IEC 14496-3, which wasn't read, nor any transcription of it or any decoder's source. The
model that wrote this had met descriptions of the split in its training and used them only to
choose what to try; every number here is a fit to ffmpeg's output.

`crates/pieria-aac/src/tables/ps_hybrid_measure.py` makes every measurement below and writes
`ps_hybrid.rs` and the hybrid tests' files. It takes about a minute and a half; a second run
wrote the same files and printed the same.

## What IID alone does

With ICC at full coherence and IID the only parameter, each channel is the mono SBR output
scaled: every band at one IID value makes the left channel the mono output times one gain and
the right times another, to within 3.8e-7 of the peak. The gains' squares sum to 2 to within
5e-7, and their ratio is the value's level in `aac-ps-syntax.md` to 1e-6 dB. The script measures
both gains for every coarse value and writes them to `tests/files/ps-hybrid-gains.txt`.

So with a different value in each band, each channel's subbands are the mono subbands scaled by
their band's gain, wherever a subband lies in one band. Where several bands meet inside a
subband, the subband's output is its mono sequence through one filter per hybrid band, each
scaled by its band's gain, summed.

## The method

The core repeats the same lines every frame, all below 2250 Hz so the lowest subbands carry
most of the output, and SBR's data stays the same, so after a few frames the output repeats
every frame. Over one repeat the output of the split subbands is linear in the filters' taps.
To leave only those subbands, every band of the subbands above them is held at IID 0, a gain
of 1: the output less the mono decode of the same frames (no parametric stereo) is then the
split subbands' output less their mono share, which the core's analysis (`aac-sbr-qmf.md`)
gives. Least squares over the 1,025 frequency bins of one repeat, both channels and two sets
of random values per setup, gives the taps.

Before the stdlib script, a scratch fit in the time domain on Pieria's own SBR subbands found
the same split. It took each subband's sequence through free filters of 15 slots, one per
parameter band, in each setup. The filters came out as turned copies of a few prototypes, which
is the model the script fits.

## The split

Each hybrid band's filter is a prototype turned by a fixed step per slot. It reaches 6 slots
either side of the slot it makes and is the same either side. A complex split of Q bands turns
band q by (2q + 1)/(2Q) of a turn per slot; the real split of 2 bands leaves band 0 as the
prototype and flips the sign of band 1's odd taps. Joining the hybrid bands of a subband is
summing them.

| Setup | Subband | Hybrid bands | Prototype | Turned | Parameter band of each hybrid band |
|---|---|---|---|---|---|
| 10 bands | 0 | 8 | P8 | complex | 0 0 1 1 1 1 0 0 |
| 10 bands | 1 | 2 | P2 | real | 2 2 |
| 10 bands | 2 | 2 | P2 | real | 3 3 |
| 20 bands | 0 | 8 | P8 | complex | 0 1 2 3 3 2 1 0 |
| 20 bands | 1 | 2 | P2 | real | 5 4 |
| 20 bands | 2 | 2 | P2 | real | 6 7 |
| 34 bands | 0 | 12 | P12 | complex | 0 1 2 3 4 5 6 6 7 2 1 0 |
| 34 bands | 1 | 8 | P8B | complex | 10 10 4 5 6 7 8 9 |
| 34 bands | 2 | 4 | P4 | complex | 10 11 12 9 |
| 34 bands | 3 | 4 | P4 | complex | 14 11 12 13 |
| 34 bands | 4 | 4 | P4 | complex | 14 15 16 13 |

The taps, from the centre outwards, as fitted:

| Prototype | 0 | 1 | 2 | 3 | 4 | 5 | 6 |
|---|---|---|---|---|---|---|---|
| P2 | 0.5000000024 | 0.3059663040 | 0.0000000010 | -0.0729313980 | -0.0000000020 | 0.0189948765 | -0.0000000002 |
| P4 | 0.2500000012 | 0.2327985529 | 0.1648630345 | 0.0777872409 | 0.0000000026 | -0.0487149796 | -0.0590821122 |
| P8 | 0.1250000003 | 0.1179371056 | 0.0988510824 | 0.0726611470 | (not observable) | 0.0227042062 | 0.0074608351 |
| P8B | 0.1250000011 | 0.1222245218 | 0.1030734362 | 0.0841704331 | 0.0541789163 | 0.0375271552 | 0.0156567488 |
| P12 | 0.0833333370 | 0.0810034810 | 0.0742831396 | 0.0639983112 | 0.0514490813 | 0.0381281068 | 0.0408117491 |

- **Fit:** the largest misfit of any bin is 1.5e-7 of the largest bin in the 10- and 20-band
  setups and 2.1e-7 in the 34-band ones, with the taps above, on values the fit didn't see.
- **Alternatives miss by far more:** two of subband 0's hybrid bands swapped in the 34-band
  setups (0.29 of the largest bin), subband 1's two bands the other way round (0.46), subband 1
  split complex (0.58), and subband 0 split into 4 (0.51).
- **P8's tap 4 can't be observed.** In both setups that use P8, its hybrid bands q and 7 - q
  follow the same band, and the pair's turns at 4 slots cancel. No parameter applied per band
  can show it, so the table holds 0. Decorrelation treats bands 0 and 7, and 1 and 6, apart,
  and shows it: 0.0454686673 (`aac-ps-decorrelate.md`).
- **The split joins back** to the subbands to within 1e-6 in both splits (a test).
  ffmpeg's output with every value at 0 equals the mono output: in the 34-band setups to 9e-10
  of a peak of 6e-3.

## The other subbands

Every subband above the split follows one parameter band. Read with one band at a time at
25 dB, every other at 0, over a header whose SBR range reaches subband 63 (a 16000 Hz core,
start 15, stop 15), each subband moved with the band below:

- **10 bands:** subbands 3 and 4 band 4; 5 and 6 band 5; 7 and 8 band 6; 9 to 13 band 7;
  14 to 22 band 8; 23 to 63 band 9.
- **20 bands:** subbands 3 to 8 bands 8 to 13; 9 and 10 band 14; 11 to 13 band 15; 14 to 17
  band 16; 18 to 22 band 17; 23 to 34 band 18; 35 to 63 band 19.
- **34 bands:** subbands 5 to 10 bands 16 to 21; 11 and 12 band 22; 13 and 14 band 23; 15
  and 16 band 24; 17 and 18 band 25; 19 and 20 band 26; 21 to 23 band 27; 24 to 26 band 28;
  27 to 29 band 29; 30 to 32 band 30; 33 to 36 band 31; 37 to 40 band 32; 41 to 63 band 33.

The script prints each map in full, below. Band 16 of the 34-band setups is shared: the third
hybrid band of subband 4 and subband 5 follow it.

## Time

The filters reach 6 slots into the next frame, yet ffmpeg's output has no delay against the
mono output: frame n's output uses subbands of frame n + 1's first 6 slots. For the split
subbands, which lie in the core's range in every stream measured, those are the core's
lookahead slots that SBR already analyses. What ffmpeg does when SBR's range starts at or below
subband 4, so that a split subband is SBR's own, wasn't measured.

## Against AudioToolbox

AudioToolbox's output for the 10- and 20-band test streams, 962 samples earlier as for SBR, is
ffmpeg's to within 8.4e-9 of a peak of 2.6e-2. For the 34-band stream it differs by 7.2e-3 of a
peak of 2.0e-2: AudioToolbox treats those setups otherwise. Pieria follows ffmpeg
(`docs/decisions/aac-ps-hybrid.md`).

## The tests

`ps::hybrid`'s tests rebuild each channel of the three IID streams from Pieria's own mono SBR
decode, through the split, the gains and the synthesis bank. Frames 2 to 4, after parametric
stereo's start (`aac-ps-syntax.md`), are within 3.8e-7 of ffmpeg's peak in each.

## What ps_hybrid_measure.py printed

```
10 bands: subbands 3 to 63 follow bands [4, 4, 5, 5, 6, 6, 7, 7, 7, 7, 7, 8, 8, 8, 8, 8, 8, 8, 8, 8, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9]
20 bands: subbands 3 to 63 follow bands [8, 9, 10, 11, 12, 13, 14, 14, 15, 15, 15, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19]
34 bands: subbands 5 to 63 follow bands [16, 17, 18, 19, 20, 21, 22, 22, 23, 23, 24, 24, 25, 25, 26, 26, 27, 27, 27, 28, 28, 28, 29, 29, 29, 30, 30, 30, 31, 31, 31, 31, 32, 32, 32, 32, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33]
20 bands: taps fitted, misfit 1.5e-07 of the largest bin
34 bands: taps fitted, misfit 1.3e-07 of the largest bin
P2: 0.5000000024, 0.3059663040, 0.0000000010, -0.0729313980, -0.0000000020, 0.0189948765, -0.0000000002
P4: 0.2500000012, 0.2327985529, 0.1648630345, 0.0777872409, 0.0000000026, -0.0487149796, -0.0590821122
P8: 0.1250000003, 0.1179371056, 0.0988510824, 0.0726611470, -, 0.0227042062, 0.0074608351
P8B: 0.1250000011, 0.1222245218, 0.1030734362, 0.0841704331, 0.0541789163, 0.0375271552, 0.0156567488
P12: 0.0833333370, 0.0810034810, 0.0742831396, 0.0639983112, 0.0514490813, 0.0381281068, 0.0408117491
10 bands, with the taps above: misfit 1.5e-07
20 bands, with the taps above: misfit 1.5e-07
34 bands, with the taps above: misfit 2.1e-07
34 bands, hybrid bands 3 and 8 of subband 0 swapped: misfit 2.9e-01
20 bands, subband 1's two bands the other way round: misfit 4.6e-01
20 bands, subband 1 split complex: misfit 5.8e-01
20 bands, subband 0 split in 4: misfit 5.1e-01
10 bands: values [-2, -5, -1, 3, -7, -6, 6, 1, -6, -2]
20 bands: values [2, -7, 7, 1, -4, -7, -6, -1, -1, -6, -4, -6, 1, -1, -7, 6, 2, -6, -4, 3]
34 bands: values [3, 2, -7, 2, 2, -1, -7, -4, -7, 1, 6, -5, -3, -1, -5, 1, -6, 2, -3, 1, 6, 3, -5, -6, 2, 2, 3, -4, -2, -6, 1, 4, -6, 2]
wrote ps_hybrid.rs and the test files
```
