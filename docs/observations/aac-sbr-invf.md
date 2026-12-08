# SBR's inverse filtering, as observed

Each frame of SBR data carries an inverse filtering mode, 0 to 3, for every noise band
(`aac-sbr.md`). Until now the decoder took every band as mode 0 (`aac-sbr-decode.md`). This file
records what ffmpeg 9.0.2's own decoder (`-c:a aac`) does with the modes: it whitens each copy's
source subband by a two-tap prediction, as strongly as a chirp factor per noise band says, and
the modes steer the chirp factors from frame to frame. SBR is defined only by the paid ISO/IEC
14496-3, which wasn't read, nor any transcription of it or any decoder's source. The model that
wrote the scripts had met descriptions of SBR in its training and used them only to choose
which forms to try; what follows is what the measurements left standing. AudioToolbox wasn't
compared.

`crates/pieria-aac/src/tables/sbr_invf_measure.py` reads the chirp factors from ffmpeg's output,
writes their constants to `sbr_invf.rs`, and writes seven test streams with ffmpeg's output for
them (`crates/pieria-aac/tests/files/sbr-decode-invf*.aac`), in about 5 seconds. Two runs wrote
the same files. The rules about frames, headers and refusals were found as in
`aac-sbr-decode.md`: candidate rules switched in a scratch build of the decoder, compared with
ffmpeg's output sample by sample; the right rule matches within about 1e-6 of the peak, the
wrong ones miss by 1e-4 to 0.1.

## The method

The copies are separated from everything else in ffmpeg's output: a stream and its twin with
every core line negated give the noise in half their sum (`aac-sbr-noise.md`), and two streams
whose envelopes differ by 10 steps of 1.5 dB give the copies in the difference of the rest
(`aac-sbr-adjust.md`). Each target subband of the range copies one source subband of the core
(`aac-sbr-patches.md`), whose slots the measured analysis bank gives (`aac-sbr-qmf.md`). In each
frame, the output samples that only that frame's slots reach (from slot 9 of the frame on) are
fitted by least squares as the synthesis bank's taps carrying each target's source at lags 0,
1 and 2, a complex weight each.

With three lags the fit leaves 3.1e-7 of the copies' peak, every mode, every frame. With one
lag, as without inverse filtering, a scratch fit of mode 3 in every band missed by 0.23 of the
peak; of mode 0, it fitted within 2.5e-7. So each copy is its source passed through a filter
of three taps, fixed over the frame: g (x(l) + c1 x(l - 1) + c2 x(l - 2)), g the copy's gain.

The script's core is the same lines in every frame, so from the third frame on each source
repeats frame after frame; the scratch fits used a new core every frame and found the same.

## The filter

The taps are the prediction of the source by its two previous slots, scaled by the chirp
factor b of the noise band the target subband lies in:

    c1 = b a0,   c2 = b² a1

where a0 and a1 minimise the sum of |x(n) + a0 x(n - 1) + a1 x(n - 2)|² over the frame's slots
n from 0 to 37: the frame's own 32 and the next frame's first six, which the analysis already
holds, with slots -1 and -2 from the last frame. Over those slots, c1 / a0 is one real factor
for every target of a noise band, within 2.5e-6, and c2 / a1 is its square within the same; the
next best span, predicting from slot -1 on, leaves 5.1e-2 between targets, and spans shorter
or longer at either end do worse.

The factor goes with the target, not the source: in the script's header, subbands 4 and 5 of
the core are copied to 18 and 19, in the second noise band, and to 30 and 31, in the fourth, and
each copy takes its own band's factor while the two bands' modes differ.

The filter runs over every slot a frame's envelopes cover, the slots past 32 included; the
gains are then worked out from the filtered copies as before. A subband whose slots are all
silent has no prediction; the decoder gives it a0 = a1 = 0, which can't show in the output since
its copies are silent too.

**Large coefficients.** When either coefficient's size, |a0| or |a1|, reaches 4, ffmpeg drops
the prediction and copies the subband as it is. Such predictions come from a source subband
that is silent until the frame's last slots: a core quiet for two frames, then silent but for
one short window late in the frame. Over 21 such streams (three onsets, the quiet frames at seven
levels), in mode 3 and again in mode 1, dropping predictions from a size between 3.9588 and
4.0137 matched every stream within 1e-5 of the peak, one at 1.0e-5. Without the drop the
streams missed by up to 0.8. A bound on |a1| alone, on |a0| alone, or on the larger of the
real and imaginary parts left no single bound that fitted every stream. The bound is on a0
and a1 as worked out, before the chirp factor: mode 1 gives the same interval as mode 3. The
test stream `sbr-decode-invf-onset.aac` holds coefficients of 3.9817 and 4.0061: a bound of
3.98 misses it by 0.10 of the peak, 4.007 by 0.041, and none at all by 0.27. The decoder uses 4.

**Precision.** For very quiet subbands the products in the prediction fall below what 32-bit
floats hold. With every line of the core at global gain 30 to 50, 32-bit arithmetic gave a
determinant of 0, turned the whitening off and missed ffmpeg's output by up to 1.1e-4 of the
peak; in 64-bit floats it matched within 2e-6. The decoder works the prediction out in 64-bit
floats. The other end, subbands loud enough to overflow, needs core lines past what these
cores carry and wasn't tried.

## The chirp factors

Each noise band's factor moves, once in every frame with SBR, toward a target its mode and its
last mode set. When the target is below the factor it moves 0.75 of the way; otherwise
0.90625. A factor that ends below the floor becomes 0. At the stream's start every factor is 0
and every last mode 0.

| Mode | after 0 | after 1 | after 2 | after 3 |
| --- | --- | --- | --- | --- |
| 0 | 0 | 0.6 | 0 | 0 |
| 1 | 0.6 | 0.75 | 0.75 | 0.75 |
| 2 | 0.9 | 0.9 | 0.9 | 0.9 |
| 3 | 0.98 | 0.98 | 0.98 | 0.98 |

The script steps four noise bands through sequences in which every mode follows every other,
and reads each band's factor frame by frame (below). Three frames of one band in one mode give
the share of the way directly, (b2 - b1) / (b1 - b0) = 1 - w: 0.9062502 rising and 0.7500003
falling. With those, every frame gives its target; each of the 16 entries agrees within 7e-7
over the 1 to 8 frames that show it.

**The floor.** Factors of 0.0153125 and less became 0 (three frames of mode 0 after 0.98, a
quarter each time), and 0.0371703 stayed. A factor can't fall between the two: below 0.45, only
repeated falls to a target of 0 make one, a quarter each frame, from at most 0.98 or at least
0.5947 (mode 0 after mode 1 after a start from 0), so two falls leave 0.0372 or more and three
0.0153 or less; the script checks it by trying every sequence of ten frames. Any floor between
the two gives the same output, so `sbr_invf.rs` holds their midpoint, 0.0262.

## From frame to frame

- **The last mode** is the one the last frame read, whether that frame was decoded or refused
  for anything after its modes: a level or noise floor out of range, a codeword ffmpeg doesn't
  read, or data running past its element. A frame refused for its grid (a pointer past the
  envelopes, borders that don't rise, more than five envelopes) leaves the modes alone; ffmpeg
  reads the grid before the modes. Each kind was tested by a refused frame of mode 0 between
  frames of mode 2 and 1, then a frame of mode 1: taking the modes where they count and not
  elsewhere matched within 7e-7 each time, and the other choice missed by 2.5e-2 or more
  wherever it was tried. Frames
  without SBR data, and the headerless frames that follow them or a refusal, read no modes.
- **Data that ends early:** ffmpeg reads on past the end of a fill element that is too short,
  into the END element's three ones and the zeros after them, and takes the modes and grids it
  reads there. Cut inside the modes (after one or two bands of three) or inside the grid, a
  single channel matched within 5e-7 when the decoder reads on into ones then zeros; reading
  zeros alone missed by 2.3e-2 to 3.4e-2, and leaving the modes out by 0.37. A pair cut right
  after its last mode, coded apart or coupled, matched within 7.8e-7. The grids read count too:
  the next frame starts counting from where they end, as after any refused frame
  (`aac-sbr-decode.md`); without that the pair missed by 0.39. The decoder assumes the END
  element follows, as it does when the fill element is the frame's last.
- **The factor** moves only in frames decoded with SBR; refused frames and frames without SBR
  leave it.
- **Headers start nothing again:** a header that changes the bands, or brings SBR back after
  frames without it, leaves the factors and modes as they were. Resetting them there missed by
  5.6e-2 to 0.1 in the test streams.
- **Noise bands a header leaves out** keep their factor and both modes, and go on from them when
  a header brings them back; the modes count by band index. Letting them fall to 0 meanwhile
  missed by 4.6e-2. In 100 random streams of class 0 grids whose headers move the range's start,
  its end and the number of noise bands every few frames, every frame matched within 1e-5 of
  the peak; with the left-out bands falling to 0, 19 of the first 40 didn't.
- **The two slots before the frame** that the prediction reads are the last frame's slots 30
  and 31 of the core's subbands, below where the last frame's range started; at and above it,
  where the last frame copied into, they are 0. That shows when a header moves the range's
  start up and a subband the last frame copied into becomes a source. The core's subbands there
  missed by 2.6e-4 of the peak, the last frame's output there by 2.4e-3. The first six slots of
  such a subband hold what `aac-sbr-decode.md` found for crossover changes.
- **A pair:** coded apart, each channel reads its own modes; coupled, the one set read serves
  both channels (`aac-sbr-syntax.md`). Each channel keeps its own factors and works out its own
  prediction from its own core.

With these rules, random streams with modes drawn per band and frame matched ffmpeg within 1e-5
of the peak in every frame: 150 single channels of random grids, pointers, sinusoids and steps
across time, 15 pairs coded apart and 30 coupled pairs. Of 1,000 single channels with header
changes, frames without SBR data and refused frames, 996 matched: two differ as without
inverse filtering (`aac-sbr-decode.md`, "What doesn't match"), and two missed by about 1e-5
in their first frame alone. Of 40 pairs switching
between coupled and apart with refused frames, 39 matched; the other missed by 1.1e-5 in its
first frame, where the gain cap meets a quiet start and that stream misses by 6.2e-6 without
inverse filtering. Six of those 40 used to differ by 0.02 to 0.7: a frame refused while SBR was
off, carrying a header, sets where the next frame starts counting, as `aac-sbr-decode.md` now
records. Without that rule, 7 of the 40 differ again.

## What doesn't match

- **Pure tones.** A core of the same two lines in every frame makes the prediction nearly
  singular, with coefficients near 2 and 1, under the bound: in mode 3 the decoder differs from
  ffmpeg by 0.46 of the peak. Worked out in 32-bit floats it differed by 0.16, with 32-bit sums
  and a 64-bit solution by 0.2, so the outcome rests on rounding. Neither a relaxed determinant
  (its second term divided by 1 + 1e-7 up to 1 + 1e-3) nor a lower bound (0.9 to 1.5)
  matched. The same core in mode 0 matches within 3.7e-6,
  and with sparse random lines added, in mode 3, within 1.3e-6.
  *(2026-12-08)* ffmpeg's own output there rests on rounding. The envelopes set the high
  band's level whatever the core's, so scaling the core by 2^(1/4) (global gain 141 instead of
  140) should leave the high band as it was, and does within 6.2e-7 of the peak for a core of
  random lines and 3.9e-6 for the tones with sparse lines added, in mode 3, frames 2 to 7. For
  the two tones alone, ffmpeg's high band moved by 0.12 of the peak, and Pieria's by 0.055.
  Where a decoder's result moves that much with an input change the arithmetic is meant to
  cancel, no rule of its can be read from its output, so this case is left as it is.
  `aac-he-signalling.md` finds the same behind the remaining differences on AudioToolbox's
  5-minute files: they sit on frames whose prediction moves with 32-bit rounding.

## What sbr_invf_measure.py printed

```
copies fitted within 3.1e-07 of their peak; targets of a band agree within 2.5e-06
prediction over slots -2 to 38: targets agree within 2.5e-06; next best -3 to 38: 5.1e-02
band 0 modes 3333333000100000 factors 0.9791924 0.9799243 0.9799927 0.9799992 0.9799999 0.2449999 0.0612498 -0.0000002 0.5437499 0.5947264 0.1486814 0.0371703 -0.0000002 -0.0000003
band 1 modes 1111112222023331 factors 0.7481866 0.7498295 0.7499834 0.7499978 0.8859367 0.8986809 0.8998757 0.8999878 0.2249967 0.8367178 0.9665668 0.9787401 0.9798813 0.8074699
band 2 modes 2222221333111032 factors 0.8992582 0.8999303 0.8999933 0.8999992 0.7874996 0.9619530 0.9783080 0.9798413 0.8074602 0.7643649 0.7535912 0.6383977 0.9479746 0.9119936
band 3 modes 0011130131002103 factors 0.5437499 0.7306638 0.7481870 0.9582673 0.2395667 0.5662092 0.9412069 0.7978016 0.6494502 0.1623624 0.8308462 0.7702114 0.6425527 0.9483641
falling: 0.7500003 of the way (band 0, frames 11 to 13, steps of 0.4460)
rising: 0.9062502 of the way (band 3, frames 2 to 4, steps of 0.1869)
mode 0 after 0: target -0.0000002 (4 frames, spread 2.1e-07)
mode 0 after 1: target 0.5999998 (4 frames, spread 1.5e-07)
mode 0 after 2: target -0.0000004 (1 frames, spread 0.0e+00)
mode 0 after 3: target -0.0000001 (2 frames, spread 1.1e-07)
mode 1 after 0: target 0.5999999 (2 frames, spread 1.5e-07)
mode 1 after 1: target 0.7499996 (7 frames, spread 6.7e-07)
mode 1 after 2: target 0.7499998 (2 frames, spread 4.3e-09)
mode 1 after 3: target 0.7499997 (3 frames, spread 4.8e-07)
mode 2 after 0: target 0.8999995 (2 frames, spread 4.4e-07)
mode 2 after 1: target 0.8999993 (1 frames, spread 0.0e+00)
mode 2 after 2: target 0.8999996 (6 frames, spread 5.4e-07)
mode 2 after 3: target 0.8999999 (1 frames, spread 0.0e+00)
mode 3 after 0: target 0.9799998 (2 frames, spread 6.8e-08)
mode 3 after 1: target 0.9799998 (3 frames, spread 1.4e-07)
mode 3 after 2: target 0.9799994 (1 frames, spread 0.0e+00)
mode 3 after 3: target 0.9799998 (8 frames, spread 6.2e-07)
dropped to 0: -0.0000000 0.0092926 0.0153125; smallest kept 0.0371703; reachable: none from 0.0153125 to 0.0371704
wrote sbr_invf.rs
invf: 16 frames, 1 channel(s), peak 0.406, ffmpeg said []
invf-changes: 13 frames, 1 channel(s), peak 0.659, ffmpeg said ['env_facs_q 255 is invalid', 'Invalid bitstream, bs_pointer points to a middle noise border outside the time borders table: 6', 'No quantized data read for sbr_dequant.']
invf-pair: 8 frames, 2 channel(s), peak 0.552, ffmpeg said ['env_facs_q 255 is invalid']
invf-short: 10 frames, 1 channel(s), peak 0.503, ffmpeg said ['Expected to read 3 SBR bytes actually read 5.', '    Last message repeated 1 times']
invf-short-pair: 10 frames, 2 channel(s), peak 0.537, ffmpeg said ['Expected to read 5 SBR bytes actually read 7.', 'Expected to read 6 SBR bytes actually read 8.']
invf-onset: 12 frames, 1 channel(s), peak 1.22, ffmpeg said []
invf-quiet: 6 frames, 1 channel(s), peak 8.13e-06, ffmpeg said []
```
