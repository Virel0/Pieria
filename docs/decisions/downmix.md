Decision: `pieria-downmix` folds decoded audio down to mono, stereo or 5.1 as ffmpeg's channel
conversion does (`docs/observations/downmix.md`): the weights its table gives for each input's
speaker, with ffmpeg's default levels (centre and surrounds 3 dB down, low-frequency left out) or
the centre, surround and low-frequency levels a host sets; divided by the largest output's sum of
weights where asked, as ffmpeg does for integer output and `rematrix_maxval=1`. Floats are mixed
in floats; samples of up to 16 bits in 32768ths, `(Σ x · w + 2^14) >> 15`; wider ones in 32-bit
floats, rounded to the nearest integer, and 24-bit sources brought back to 24 bits by dropping the
low byte, as ffmpeg's ALAC encoder takes them. Inputs of speakers the table doesn't place
(heights, wides, a second low-frequency channel) are refused, as are fewer inputs than outputs.
Where the speakers aren't known, a count's are those ffmpeg assumes, but for three channels, which
ffmpeg takes as 2.1.

`pieria convert` folds down with `--channels 1|2|6` (ffmpeg's `-ac`, as Melete's music conversion
asks for stereo) and `--levels CENTRE,SURROUND,LFE` (a stereo fold-down at those levels, as
Melete's transcodes ask `aresample` for), always scaled so no output passes full scale, since ALAC
holds integers. The same weights apply to every source. Decided 2026-12-06: Melete's levels apply
to AC-3 and E-AC-3 too; ffmpeg used the stream's cmixlev/surmixlev and dropped the LFE there, so
these downmixes change when Melete moves to Pieria.

`pieria convert --to eac3|ac3` folds a source AC-3 has no layout for (7.1, 6.1, 7.0 and the like)
into 5.1 with the side pair, or 5.0 without a low-frequency channel, as ffmpeg folds them when
encoding: the side pair kept, a back pair 3 dB down into the sides where there is a side pair
(else in their place), a back centre 3 dB down into each side, the front pair beside the centre
into the front pair, nothing scaled down; E-AC-3's encoder takes floats.

Why: a host that switches from ffmpeg should get the same sound, so the weights are ffmpeg's,
measured, and the levels Melete sets mean what they mean to ffmpeg. Against ffmpeg, on 5.1, 6.1,
7.1 and 4.0 sources of 16 and 24 bits and floats, for Melete's four uses: the 5.1 fold-downs of
16-bit 6.1 and 7.1 matched exactly; the rest within one step of the output's bit depth, but
Melete's downmix of 16-bit 7.1, within four, where ffmpeg's 16-bit weights are off the nearest
32768ths in a way the observations couldn't explain. Floats came within two units in the last
place. AC-3 and E-AC-3 were compared with ffmpeg run on the same audio decoded to PCM first, so
that it applies the levels asked for: within one step of 24 bits, and within 437 steps (5·10⁻⁵ of
full scale) against Pieria's own decoding, the decoders' difference. Under ffmpeg, Melete's
downmix never applied to those streams, whose frames' levels won; Pieria applies the levels Melete
asks for, so they mean the same for every source.

Date: 2026-12-06
