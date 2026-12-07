# SBR's gains, as observed

SBR scales its copies of the core (`aac-sbr-patches.md`) so that each band of its range carries
the energy its envelope asks for. How, from the envelope values and the header's limiter,
interpolation and smoothing fields, was measured from crafted frames decoded by ffmpeg 9.0.2's
own decoder (`-c:a aac`) and Apple's AudioToolbox through `afconvert`. SBR is defined only by
the paid ISO/IEC 14496-3, which wasn't read, nor any transcription of it or any decoder's
source. The model that wrote the scripts had met descriptions of these steps in its training
and used them only to choose which forms to try; what follows is what the measurements left
standing.

`crates/pieria-aac/src/tables/sbr_adjust.py` reads one header's gains;
`sbr_adjust_measure.py` runs every experiment below, writes `sbr_adjust.rs`, the test fixture
`crates/pieria-aac/src/sbr/adjust/limiters.txt` and ffmpeg's output for the test stream
`crates/pieria-aac/tests/files/sbr-adjust-ffmpeg.f32`.

Every stream here has noise floors of 30, the least noise ffmpeg takes, and no sinusoids;
`aac-sbr-noise.md` measures the noise floors.

## Reading the gains

The core is the same lines of random sign in every frame, so after a few frames both decoders'
output repeats every frame. Two decodes whose envelopes differ by 10 steps of 1.5 dB (5 of
3 dB) give the high band alone, as in `aac-sbr-qmf.md`. Each target subband of it is its
source's sequence, measured by the analysis bank, times a gain per envelope, through the
synthesis bank. Those signals are known, so the gains are what weights them to the high band,
solved by least squares over the frequency bins of one repeat. They fit within 0.03% of the
peak bin, and every gain comes out real and positive, to within 0.0003 radians.

## The energy an envelope asks for

E is the mean energy of a target's source over the envelope's slots, and v the envelope's value
for the band holding the target. For every target:

- In 1.5 dB steps, |G|² E = 2^(v/2 - 31) (log2 within 0.00015 of it).
- In 3 dB steps, |G|² E = 2^(v - 31) (within 0.0008).

The scale is that of the QMF banks as `aac-sbr-qmf.md` measured them, with the core's samples
as both decoders give them.

**Interpolation** (the header's interpol_freq): set, each subband takes its own E. Clear, E is
the mean over all the band's subbands, including any no copy reaches, which count as 0.

**Where envelopes start:** with two FIXFIX envelopes a frame, the first covers analysis slots 0
to 15 of the frame and the second 16 to 31. Moving the border a slot either way leaves a misfit
of 26% or more against 0.019% in place.

## The limiter

The header's limiter_gains holds each gain to a limit times its limiter band's own gain, then
raises the whole limiter band to give back the energy held back:

1. In a limiter band, R is the sum of the energies the envelopes ask for over all its
   subbands, copied or not, and S the sum of E over them.
2. Each gain sqrt(v-energy / E) is held to at most L sqrt(R / S). L is 0.70794 (-3 dB),
   1.00000 and 1.41254 (+3 dB) for limiter_gains 0, 1 and 2, measured to 0.00006; 3 sets no
   limit.
3. All the band's gains are then raised together by sqrt(R / sum of E |G|²), at most 1.58493
   (+4 dB, measured to 0.00004).

The limiter's bands come from the header's limiter_bands:

- **0:** one band over the whole range.
- **1 to 3:** the edges start as the low-resolution bands' edges and each copy's first subband.
  A copy's first subband and the end of the last copy are kept. Walking up, wherever two
  neighbouring edges are closer than a threshold in octaves, the upper one goes unless kept,
  else the lower one unless kept, and the walk goes on from the next pair; two kept edges both
  stay.

The thresholds that fit every header read, as the critical ratios of two subbands around
them: limiter_bands 1, from 0.40663 octaves (log2 57/43) to 0.41504 (log2 4/3); 2, from
0.24393 (log2 45/38) to 0.24511 (log2 32/27); 3, from 0.16227 (log2 47/42) to 0.16350
(log2 28/25). Any threshold between the bounds gives limiter bands that fit every header read,
and gives every header not read the same limiter bands, among the 7,090 headers of
`aac-sbr-patches.md`; Pieria tables each interval's middle.

**Where the copies stop short of the range's end**, its end is not a copy's end and isn't
kept, so the walk can drop it. ffmpeg then gives the copies above the last edge left no gain:
they are empty. That is where `aac-sbr-patches.md` saw ffmpeg empty copies in a band the
copies don't fill. AudioToolbox keeps the range's end as an edge.

The headers read: one for each different pair of low-resolution table and copies, 4,472 in
all, of which every one whose copies stop short (378), 152 others spread across the rest, and
the 15 more whose limiter bands change within the first thresholds found; each limiter_bands
setting, limit -3 dB, high-resolution envelopes of random values.

## Smoothing

With smoothing on (the header's smoothing_mode clear), the gain at slot l is
w0 g(l) + w1 g(l-1) + ... + w4 g(l-4), g the gains above slot by slot, across envelope and frame
borders. The weights read 0.33337, 0.30141, 0.21827, 0.11519 and 0.03177, and weight 5 is
0.00001: within 0.0001 of cos²(πi/10)/3, which Pieria tables. Smoothing the energies instead
of the gains leaves a misfit of 19% (a check made outside the script). With smoothing off, the gain steps at the envelope's border.

The gains smoothed are the limiter's: Pieria's test frame, limited and smoothed, matches ffmpeg
in that order. Before the first frame nothing could be read, since the first slots carry no
signal; the noise could be read there, and Pieria starts the gains as the noise starts
(`aac-sbr-noise.md`).

## Where the decoders differ

AudioToolbox's gains are ffmpeg's in every experiment above, and with limiter_bands 2 its limiter
bands are ffmpeg's in the 60 headers read whose copies reach the range's end. Of the 377 whose copies stop short,
AudioToolbox keeps the range's end as an edge in 340, where ffmpeg can drop it; in the other
37, AudioToolbox's top limiter bands fit neither way. Those are the bands that hold the
subbands AudioToolbox fills with noise where ffmpeg leaves them empty (`aac-sbr-bands.md`).

## What sbr_adjust_measure.py printed

It took about 30 seconds, fourteen headers at a time. Progress lines are cut.

    interpolation 1, 1 envelope(s) in 1.5 dB steps, aac: fit within 0.00026; log2(|G|^2 E) - v/2 from -31.00015 to -30.99971; turn at most 6.6e-05
    interpolation 1, 1 envelope(s) in 1.5 dB steps, at: fit within 0.00026; log2(|G|^2 E) - v/2 from -31.00015 to -30.99971; turn at most 6.6e-05
    interpolation 1, 2 envelope(s) in 3 dB steps, aac: fit within 0.00025; log2(|G|^2 E) - v from -31.00032 to -30.99919; turn at most 0.00031
    interpolation 1, 2 envelope(s) in 3 dB steps, at: fit within 0.00025; log2(|G|^2 E) - v from -31.00032 to -30.99919; turn at most 0.00031
    interpolation 0, 1 envelope(s) in 1.5 dB steps, aac: fit within 0.00027; log2(|G|^2 E) - v/2 from -31.00014 to -30.99975; turn at most 0.0001
    interpolation 0, 1 envelope(s) in 1.5 dB steps, at: fit within 0.00027; log2(|G|^2 E) - v/2 from -31.00014 to -30.99975; turn at most 0.0001
    interpolation 0, 2 envelope(s) in 3 dB steps, aac: fit within 0.00021; log2(|G|^2 E) - v from -31.00084 to -30.99916; turn at most 0.00024
    interpolation 0, 2 envelope(s) in 3 dB steps, at: fit within 0.00021; log2(|G|^2 E) - v from -31.00084 to -30.99916; turn at most 0.00024
      envelopes starting at slots 30 and 14: misfit 0.37
      envelopes starting at slots 31 and 15: misfit 0.26
      envelopes starting at slots 0 and 16: misfit 0.00019
      envelopes starting at slots 1 and 17: misfit 0.31
      envelopes starting at slots 2 and 18: misfit 0.45
    smoothing (aac): misfit 0.00018; weights 0.33337 0.30141 0.21827 0.11519 0.03177 0.00001; imaginary parts at most 8e-05
    smoothing (at): misfit 0.00018; weights 0.33337 0.30141 0.21827 0.11519 0.03177 0.00001; imaginary parts at most 8e-05
    smoothing weights against cos^2(pi i / 10) / 3: within 9.8e-05
    limiter_gains 0 (aac): fit within 0.00039; 11 of 25 gains held, at 0.70790 to 0.70796 times the band's; all raised by 1.58493
    limiter_gains 0 (at): fit within 0.00039; 11 of 25 gains held, at 0.70790 to 0.70796 times the band's; all raised by 1.58493
    limiter_gains 1 (aac): fit within 0.00038; 2 of 25 gains held, at 0.99999 to 1.00000 times the band's; all raised by 1.58490
    limiter_gains 1 (at): fit within 0.00038; 2 of 25 gains held, at 0.99999 to 1.00000 times the band's; all raised by 1.58490
    limiter_gains 2 (aac): fit within 0.00038; 2 of 25 gains held, at 1.41253 to 1.41255 times the band's; all raised by 1.58413
    limiter_gains 2 (at): fit within 0.00038; 2 of 25 gains held, at 1.41253 to 1.41255 times the band's; all raised by 1.58413
    limits [-3.0, 0.0, 3.0] dB, boost at most 4.0 dB
    headers with different tables: 4472 ; copies stopping short of the end: 378 ; others read: 152
    read 2078 of 2120 (the rest refused or misread)
    limiter_bands 1, first pass: thresholds fitting every header from 0.40526 to 0.41504 octaves
    limiter_bands 2, first pass: thresholds fitting every header from 0.24393 to 0.24511 octaves
    limiter_bands 3, first pass: thresholds fitting every header from 0.16046 to 0.16350 octaves
    headers whose limiter bands change within those thresholds, not yet read: 15
    limiter_bands 1: 502 headers; thresholds fitting all from 0.40663 to 0.41504 octaves (log2 of 57/43 to 4/3), one run: True
    limiter_bands 2: 526 headers; thresholds fitting all from 0.24393 to 0.24511 octaves (log2 of 45/38 to 32/27), one run: True
    limiter_bands 3: 537 headers; thresholds fitting all from 0.16227 to 0.16350 octaves (log2 of 47/42 to 28/25), one run: True
    limiter_bands 0: one band over the range fits 527 of 527 headers
    limiter_bands 1: 176 headers lose the range's end as an edge and leave copies above their last edge empty; keeping the end would fit 37 of them
    limiter_bands 2: 151 headers lose the range's end as an edge and leave copies above their last edge empty; keeping the end would fit 37 of them
    limiter_bands 3: 81 headers lose the range's end as an edge and leave copies above their last edge empty; keeping the end would fit 37 of them
    AudioToolbox, limiter_bands 2, copies stopping short: 377 headers read; ffmpeg's limiter bands fit 226, keeping the range's end as an edge fits 340
    AudioToolbox, limiter_bands 2, others: 60 headers read; ffmpeg's limiter bands fit 60, keeping the range's end as an edge fits 60
