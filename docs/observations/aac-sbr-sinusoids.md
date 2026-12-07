# SBR's sinusoids, as observed

An SBR frame can flag any high-resolution band of its range to hold a sinusoid: a steady tone
added on top of the copies and the noise (`aac-sbr-adjust.md`, `aac-sbr-noise.md`). Where the
tone sits, how it turns from slot to slot, how loud it is and what it does to the copies, the
noise and the limiter was measured from crafted frames decoded by ffmpeg 9.0.2's own decoder
(`-c:a aac`) and Apple's AudioToolbox through `afconvert`. SBR is defined only by the paid
ISO/IEC 14496-3, which wasn't read, nor any transcription of it or any decoder's source. The
model that wrote the scripts had met descriptions of these steps in its training and used them
only to choose which forms to try; what follows is what the measurements left standing.

`crates/pieria-aac/src/tables/sbr_sine_measure.py` runs every experiment below in about 15
seconds and writes ffmpeg's output for the test stream
`crates/pieria-aac/tests/files/sbr-sine-ffmpeg.f32`. A sinusoid doesn't depend on the core,
so the separation of `aac-sbr-noise.md` gives it together with the noise, and the noise table
measured there accounts for the rest.

## Where it sits and how it turns

A flagged band from lo to hi holds its sinusoid in subband (lo + hi) / 2, rounded down: 16 for
16 to 17, 21 for 20 to 22, 34 for 32 to 36 and 38 for 36 to 41. At slot l of a frame its value
is its level times -(j (-1)^t)^l, t the subband: -1 at slot 0, then turning by +j a slot in an
even subband and by -j in an odd one. Each fits within 1.9e-6 of the peak; the next best
subband or turn misses by 0.096 or more.

## How loud, and what gives way

For a sinusoid in subband t, R the energy the envelope asks for there and Q its noise floor's
(`aac-sbr-noise.md`):

- The sinusoid's level is sqrt(R / (1 + Q)), the share the copies would otherwise take.
- Subband t has no noise.
- In the envelope's band that holds subband t, every subband's copy takes the noise's share
  instead: |G|² = R Q / ((E + 2^-37) (1 + Q)). That is the envelope's band, low- or
  high-resolution as the envelope is, not the flagged band: with envelopes across the
  low-resolution bands, a sinusoid in band 18 to 19 cuts the copies in 19 too.

With noise floors of 0, 6 and 12 and envelopes across the high-resolution bands, the noise and
sinusoid levels fit this within 1.1e-6 in both decoders, and the copies in the flagged band 20
to 22 come out at Q (1 + Q) |G|² E / R of 61.61 for Q of 64 and 0.0163 for Q of 1/64: Q
times the limiter's boost squared, 0.96266 and 1.04033, which the other subbands show alone.

## The limiter

The sinusoid isn't held by the limiter, but its energy counts in the boost, and the boost
raises it with the rest of its limiter band. The boost can lower a band, too: at a noise floor
of 0 above, the flagged band's copies and noise carry more than its envelope asks, and the
boost lowers the whole limiter band, by sqrt(0.96266) = 0.98115. With the limit at -3 dB and envelopes across the
low-resolution bands, the rule fits within 1.6e-5 in five cases; holding the sinusoid by its
subband's share misses by up to 3.3, and letting only the flagged high-resolution band's
copies give way by up to 0.71.

## Over time

A sinusoid flagged in one frame of a FIXFIX grid holds from that frame's first slot to its
last, stepping with the envelopes: its level isn't smoothed (smoothing it misses by 0.047).
Its subband's noise stops for those slots and comes back after them smoothed as if it had
never stopped (starting it from zero misses by 0.96). With smoothing on and envelopes
alternating, the rule fits frames 1 to 3 within 8.4e-6.

## Where the decoders differ

Nowhere measured: AudioToolbox places, turns and scales sinusoids as ffmpeg does, and its
noise and sinusoid levels, with and without the limiter, fit the same rule as ffmpeg's as
closely.

## What sbr_sine_measure.py printed

    where the sinusoid sits:
      aac, band 16 to 17: sinusoid in subband 16 turning by +j a slot, misfit 1.7e-06 (next best 0.1); phase at slot 0 0.0000
      at, band 16 to 17: sinusoid in subband 16 turning by +j a slot, misfit 1.7e-06 (next best 0.1); phase at slot 0 -0.0000
      aac, band 20 to 22: sinusoid in subband 21 turning by -j a slot, misfit 1.6e-06 (next best 0.1); phase at slot 0 -0.0000
      at, band 20 to 22: sinusoid in subband 21 turning by -j a slot, misfit 1.7e-06 (next best 0.1); phase at slot 0 -0.0000
      aac, band 32 to 36: sinusoid in subband 34 turning by +j a slot, misfit 1.9e-06 (next best 0.12); phase at slot 0 0.0000
      at, band 32 to 36: sinusoid in subband 34 turning by +j a slot, misfit 1.9e-06 (next best 0.12); phase at slot 0 0.0000
      aac, band 36 to 41: sinusoid in subband 38 turning by +j a slot, misfit 1.4e-06 (next best 0.096); phase at slot 0 -0.0000
      at, band 36 to 41: sinusoid in subband 38 turning by +j a slot, misfit 1.4e-06 (next best 0.096); phase at slot 0 -0.0000
    how loud:
      floor 0, aac: sinusoids in bands 4 and 11, noise and sinusoid levels within 1.1e-06 of the rule (read with misfit 1.7e-06)
      floor 0, at: sinusoids in bands 4 and 11, noise and sinusoid levels within 1.1e-06 of the rule (read with misfit 1.7e-06)
      floor 6, aac: sinusoids in bands 4 and 11, noise and sinusoid levels within 4.6e-07 of the rule (read with misfit 1.6e-06)
      floor 6, at: sinusoids in bands 4 and 11, noise and sinusoid levels within 5e-07 of the rule (read with misfit 1.7e-06)
      floor 12, aac: sinusoids in bands 4 and 11, noise and sinusoid levels within 4e-07 of the rule (read with misfit 7.5e-07)
      floor 12, at: sinusoids in bands 4 and 11, noise and sinusoid levels within 4.1e-07 of the rule (read with misfit 7.9e-07)
      floor 0: copies' |G|^2 E (1 + Q) / reference in the flagged band 20 to 22: 61.61021 61.61025, elsewhere 0.96263 to 0.96269; Q = 64.00000 (misfit 1.5e-05)
      floor 6: copies' |G|^2 E (1 + Q) / reference in the flagged band 20 to 22: 0.99998 0.99999, elsewhere 0.99998 to 1.00000; Q = 1.00000 (misfit 6.1e-05)
      floor 12: copies' |G|^2 E (1 + Q) / reference in the flagged band 20 to 22: 0.01625 0.01626, elsewhere 1.04032 to 1.04035; Q = 0.01562 (misfit 5.7e-05)
    under the limiter:
      aac, sinusoid in band 2, floor 0 (read with misfit 1.4e-06): envelope band, sinusoid not held: within 5.8e-06; envelope band, sinusoid held: within 3.3; high-resolution band, sinusoid not held: within 0.71; high-resolution band, sinusoid held: within 4.5
      at, sinusoid in band 2, floor 0 (read with misfit 1.5e-06): envelope band, sinusoid not held: within 5.8e-06; envelope band, sinusoid held: within 3.3; high-resolution band, sinusoid not held: within 0.71; high-resolution band, sinusoid held: within 4.5
      aac, sinusoid in band 3, floor 0 (read with misfit 1.3e-06): envelope band, sinusoid not held: within 5.8e-06; envelope band, sinusoid held: within 3.3; high-resolution band, sinusoid not held: within 0.71; high-resolution band, sinusoid held: within 4.5
      at, sinusoid in band 3, floor 0 (read with misfit 1.3e-06): envelope band, sinusoid not held: within 6e-06; envelope band, sinusoid held: within 3.3; high-resolution band, sinusoid not held: within 0.71; high-resolution band, sinusoid held: within 4.5
      aac, sinusoid in band 3, floor 3 (read with misfit 1.2e-06): envelope band, sinusoid not held: within 5.8e-06; envelope band, sinusoid held: within 3.1; high-resolution band, sinusoid not held: within 0.61; high-resolution band, sinusoid held: within 3.3
      at, sinusoid in band 3, floor 3 (read with misfit 1.3e-06): envelope band, sinusoid not held: within 6e-06; envelope band, sinusoid held: within 3.1; high-resolution band, sinusoid not held: within 0.61; high-resolution band, sinusoid held: within 3.3
      aac, sinusoid in band 4, floor 0 (read with misfit 1.4e-06): envelope band, sinusoid not held: within 1.6e-05; envelope band, sinusoid held: within 1.6e-05; high-resolution band, sinusoid not held: within 3.2e-05; high-resolution band, sinusoid held: within 3.2e-05
      at, sinusoid in band 4, floor 0 (read with misfit 1.4e-06): envelope band, sinusoid not held: within 1.6e-05; envelope band, sinusoid held: within 1.6e-05; high-resolution band, sinusoid not held: within 3.2e-05; high-resolution band, sinusoid held: within 3.2e-05
      aac, sinusoid in band 11, floor 6 (read with misfit 1.3e-06): envelope band, sinusoid not held: within 5.9e-06; envelope band, sinusoid held: within 5.9e-06; high-resolution band, sinusoid not held: within 5.9e-06; high-resolution band, sinusoid held: within 5.9e-06
      at, sinusoid in band 11, floor 6 (read with misfit 1.3e-06): envelope band, sinusoid not held: within 5.9e-06; envelope band, sinusoid held: within 5.9e-06; high-resolution band, sinusoid not held: within 5.9e-06; high-resolution band, sinusoid held: within 5.9e-06
    over time:
      sinusoid in frame 2 only, smoothing on: the rule fits frames 1 to 3 within 8.4e-06
      sinusoid in frame 2 only, smoothing on: the sinusoid smoothed fits frames 1 to 3 within 0.047
      sinusoid in frame 2 only, smoothing on: the noise starting from zero after it fits frames 1 to 3 within 0.96
    test stream written
