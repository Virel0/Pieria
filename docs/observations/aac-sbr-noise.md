# SBR's noise, as observed

Besides its copies of the core (`aac-sbr-adjust.md`), SBR adds noise to each subband of its
range, as much as the noise floors ask for. Where that noise comes from, how loud it is and
what the limiter and smoothing do to it was measured from crafted frames decoded by ffmpeg
9.0.2's own decoder (`-c:a aac`) and Apple's AudioToolbox through `afconvert`. SBR is defined
only by the paid ISO/IEC 14496-3, which wasn't read, nor any transcription of it or any
decoder's source. The model that wrote the scripts had met descriptions of these steps in its
training and used them only to choose which forms to try; what follows is what the
measurements left standing.

`crates/pieria-aac/src/tables/sbr_floor.py` separates and reads the noise;
`sbr_floor_measure.py` runs every experiment below in about 50 seconds and writes
`sbr_floor.rs` and ffmpeg's output for the test stream
`crates/pieria-aac/tests/files/sbr-noise-ffmpeg.f32`. Two runs wrote the same files.

No stream here has a sinusoid; `aac-sbr-sinusoids.md` measures them.

## Separating the noise

The noise doesn't depend on the core. Decoding a stream and the same stream with the sign of
every line of the core flipped gives the low band and copies negated and the noise unchanged,
so half the sum of the two outputs is the noise alone and half the difference is the rest.
Two different cores under the same SBR data give noise parts within 2.6e-9 of each other, of a
peak of 0.0094.

## The table

The noise in subband t at slot l is a level times entry

    (l (k2 - kx) + t - kx) mod 512

of a table of 512 complex values, kx to k2 being SBR's range and l counting slots from the
stream's start: each slot moves on through the table by the range's width. The table was
fitted by least squares from the two lowest subbands of a range of 25, loud, every other
subband near silent, over 768 slots, where each entry is read about three times; the fit
leaves a misfit of 2.3e-6 of the peak. Its real and imaginary parts all lie between -1 and 1;
the mean of |W|² is 1.0032.

With that table, the noise over whole ranges, every subband loud, is predicted from the
stream's first sample within 1.8e-6 of the peak for ranges 25, 28 and 11 subbands wide.
Counting from t instead of t - kx, moving by one more or one less than the width a slot, or a
table of 511 entries misses by 1.2 to 1.6.

## How loud

A noise floor value q, from 0 to 30, gives Q = 2^(6 - q). For a subband whose envelope asks
for an energy R per slot (`aac-sbr-adjust.md`), the noise's level is sqrt(R Q / (1 + Q)): its
square over R was 0.984615, 0.888890, 0.500004, 0.015385 and 0.000061 for q of 0, 3, 6, 12 and
20, against Q / (1 + Q) of 0.984615, 0.888889, 0.500000, 0.015385 and 0.000061. The copies
make up the rest: |G|² E (1 + Q) = R within 0.00003 for q of 0, 6 and 12, E being the copy's
energy.

**An energy floor:** each subband's E has 2^-37 added before its gain is taken,
G = sqrt(R / ((E + 2^-37) (1 + Q))). It shows when the core is quiet: the copies then fall
short of R and the limiter's boost lifts the noise to make up the energy, by 1.29099, 1.05409
and 1.00387 at global gains of 104, 112 and 120 (the core 54, 42 and 30 dB below its level
elsewhere, at 140). Solving for the floor from each lift gives 2^-37.0000, the same with two
envelopes a frame (E over 16 slots instead of 32) and with interpolation off (E a band's
mean). The floor isn't added to the limiter's sum of E nor to the energy the boost divides
by: on a quiet core, adding it to the sum of E misses by 0.066 against 6e-6, and adding it to
the boost's divisor by 5e-4 or more (checks made outside the script).

## The limiter

The limiter (`aac-sbr-adjust.md`) holds each subband's noise by the share it holds its gain,
min(G, Gmax) / G, with G as above and Gmax its limit over the band's plain sum of E, then
raises the noise with the gains by the band's boost. The boost now makes up the energy of the
copies and the noise together: sqrt(sum of R / sum of (E G² + noise²)), at most +4 dB. With
the limit at -3 dB, three random sets of envelope values and noise floors from 0 to 14, the
noise levels fit this within 6e-6, 6 subbands held, and with interpolation off within 6.2e-6,
17 held.

## Smoothing

With smoothing on, the noise level is smoothed slot by slot by the same weights as the gains
(`aac-sbr-adjust.md`): from slot 32 on, levels read slot by slot fit within 1.1e-5.

**Before the first frame**, the first envelope's noise is flat from slot 0, as if the
smoothing's history held that envelope's level: that fits within 0.00051, and a history of
zeros misses by 2. The 0.0003 to 0.0005 left over is the boost of those first slots, where
the core is near silent and the energy floor takes a share of the copies' energy. The copies
themselves can't show the gains' history there, since the first slots carry none of the core;
Pieria starts the gains the same way as the noise.

## A new header

A header in mid-stream that changes start, stop, crossover, frequency scale, alter scale or
noise bands starts everything again: the table is read from entry 0 again at that frame's
first slot, and the frame's first envelope is not smoothed toward the last one. A header that
changes limiter bands, limiter gains, interpolation or smoothing mode, or nothing, goes on:
the index keeps counting, and the smoothing carries on from the frame before.

## Where the decoders differ

AudioToolbox draws the same noise from the same table, read the same way: its noise over a
whole range is predicted within 1.5e-6 by the table fitted from ffmpeg. Its levels are
ffmpeg's in every header below where both keep the same limiter bands.

Subbands of the range that no copy reaches get noise and no copy, in both decoders, as long as
a limiter band holds them. With one limiter band over a range of 11 whose copies stop 2
subbands short, both decoders give all 11 subbands the noise, lifted by 1.0488 = sqrt(11 / 10).
With limiter_bands 2, ffmpeg's limiter bands end at subband 19 and it leaves 19 to 21 empty,
copies and noise; AudioToolbox keeps the range's end as an edge (`aac-sbr-adjust.md`) and gives
15 to 21 the noise lifted by 1.0801. That is what `aac-sbr-bands.md` saw as AudioToolbox
filling uncovered subbands where ffmpeg leaves them empty: the difference is the limiter's
edges, not the noise.

## What sbr_floor_measure.py printed

    noise part with two different cores: largest difference 2.6e-09 of a peak 0.0094
    table: 512 entries, from subbands 16 and 17 over 768 slots: misfit 2.3e-06; mean |W|^2 1.0032; parts from -0.99999 to 0.99987
      range 16 to 41 (width 25), aac, index: misfit 1.4e-06 from sample 0
      range 16 to 41 (width 25), at, index: misfit 1.5e-06 from sample 2048
      range 13 to 41 (width 28), aac, index: misfit 1.5e-06 from sample 0
      range 13 to 41 (width 28), aac, t instead of t - kx: misfit 1.2 from sample 0
      range 13 to 41 (width 28), aac, width - 1 a slot: misfit 1.3 from sample 0
      range 13 to 41 (width 28), aac, width + 1 a slot: misfit 1.4 from sample 0
      range 13 to 41 (width 28), aac, 511 entries: misfit 1.6 from sample 0
      range 18 to 29 (width 11), aac, index: misfit 1.8e-06 from sample 0
    noise floor  0: level^2 / reference 0.984615, Q/(1+Q) with Q = 2^(6-q) 0.984615; misfit 1.5e-06
    noise floor  3: level^2 / reference 0.888890, Q/(1+Q) with Q = 2^(6-q) 0.888889; misfit 1.5e-06
    noise floor  6: level^2 / reference 0.500004, Q/(1+Q) with Q = 2^(6-q) 0.500000; misfit 1.5e-06
    noise floor 12: level^2 / reference 0.015385, Q/(1+Q) with Q = 2^(6-q) 0.015385; misfit 2e-06
    noise floor 20: level^2 / reference 0.000061, Q/(1+Q) with Q = 2^(6-q) 0.000061; misfit 2.7e-05
    noise floor  0: copies' |G|^2 E (1 + Q) / reference from 0.99997 to 1.00000; misfit 6.1e-05
    noise floor  6: copies' |G|^2 E (1 + Q) / reference from 0.99998 to 1.00000; misfit 6.1e-05
    noise floor 12: copies' |G|^2 E (1 + Q) / reference from 0.99998 to 1.00001; misfit 6.1e-05
    limiter, interpolation 1: noise levels within 6e-06 of the rule over 3 headers (6 subbands held)
    limiter, interpolation 0: noise levels within 6.2e-06 of the rule over 3 headers (17 subbands held)
    global gain 104, 1 envelope(s), interpolation 1: noise lifted by 1.29099; energy added 2^-37.0000
    global gain 112, 1 envelope(s), interpolation 1: noise lifted by 1.05409; energy added 2^-37.0000
    global gain 120, 1 envelope(s), interpolation 1: noise lifted by 1.00387; energy added 2^-37.0000
    global gain 104, 2 envelope(s), interpolation 1: noise lifted by 1.28350; energy added 2^-37.0000
    global gain 104, 1 envelope(s), interpolation 0: noise lifted by 1.29099; energy added 2^-37.0000
    smoothing: noise levels per slot misfit 1.3e-06; slots 0 to 15 from 1.00030 to 1.00051 of the first envelope's level
      against the gains' smoothing with the first level as history: slots 0 to 31 within 0.00051, 32 to 79 within 1.1e-05
      against the gains' smoothing with zeros as history: slots 0 to 31 within 2, 32 to 79 within 1.1e-05
      new header, start changed: the index starts again (misfit 1.8e-06, the other 1); first levels after it 1.0000 1.0000 1.0000 1.0000 1.0000
      new header, stop changed: the index starts again (misfit 1.6e-06, the other 1); first levels after it 1.0000 1.0000 1.0000 1.0000 1.0000
      new header, xover changed: the index starts again (misfit 1.4e-06, the other 0.97); first levels after it 1.0000 1.0000 1.0000 1.0000 1.0000
      new header, freq_scale changed: the index starts again (misfit 1.4e-06, the other 0.98); first levels after it 1.0000 1.0000 1.0000 1.0000 1.0000
      new header, alter_scale changed: the index starts again (misfit 1.4e-06, the other 0.98); first levels after it 1.0000 1.0000 1.0000 1.0000 1.0000
      new header, noise_bands changed: the index starts again (misfit 1.4e-06, the other 0.98); first levels after it 1.0000 1.0000 1.0000 1.0000 1.0000
      new header, limiter_bands changed: the index goes on (misfit 1.6e-06, the other 0.95); first levels after it 0.4167 0.6805 0.8714 0.9722 1.0000
      new header, limiter_gains changed: the index goes on (misfit 1.7e-06, the other 0.95); first levels after it 0.4167 0.6805 0.8714 0.9722 1.0000
      new header, interpol_freq changed: the index goes on (misfit 1.7e-06, the other 0.95); first levels after it 0.4167 0.6805 0.8714 0.9722 1.0000
      new header, smoothing_mode changed: the index goes on (misfit 1.6e-06, the other 0.95); first levels after it 1.0000 1.0000 1.0000 1.0000 1.0000
      new header, none changed: the index goes on (misfit 1.7e-06, the other 0.95); first levels after it 0.4167 0.6805 0.8714 0.9722 1.0000
    AudioToolbox against ffmpeg where copies stop short:
      aac, limiter_bands 0, range 11 to 22, copies to 20: levels 11:1.0488 12:1.0488 13:1.0488 14:1.0488 15:1.0488 16:1.0488 17:1.0488 18:1.0488 19:1.0488 20:1.0488 21:1.0488 (misfit 1.6e-06)
        limiter edges [11, 22]: within 2.8e-07
      at, limiter_bands 0, range 11 to 22, copies to 20: levels 11:1.0488 12:1.0488 13:1.0488 14:1.0488 15:1.0488 16:1.0488 17:1.0488 18:1.0488 19:1.0488 20:1.0488 21:1.0488 (misfit 1.6e-06)
        limiter edges [11, 22]: within 2.9e-07
      aac, limiter_bands 2, range 11 to 22, copies to 20: levels 11:1.0000 12:1.0000 13:1.0000 14:1.0000 15:1.0000 16:1.0000 17:1.0000 18:1.0000 19:0.0000 20:0.0000 21:0.0000 (misfit 1.3e-06)
        limiter edges [11, 15, 19]: within 2.1e-07
        limiter edges [11, 15, 22] (range's end kept): within 1.1
      at, limiter_bands 2, range 11 to 22, copies to 20: levels 11:1.0000 12:1.0000 13:1.0000 14:1.0000 15:1.0801 16:1.0801 17:1.0801 18:1.0801 19:1.0801 20:1.0801 21:1.0801 (misfit 1.6e-06)
        limiter edges [11, 15, 19]: within 1.1
        limiter edges [11, 15, 22] (range's end kept): within 2.3e-07
    test stream: noise edges [16, 20, 28, 41]; written
