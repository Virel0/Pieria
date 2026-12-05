# E-AC-3 in ffmpeg 9.0.2, as observed

Annex E of ETSI TS 102 366 defines E-AC-3, and `pieria-ac3` follows it; this records what
ffmpeg's encoder writes, which decides what its test files can cover, and how ffmpeg's decoder
behaves where the annex leaves a choice or where the two differ. It was learned by running
ffmpeg 9.0.2 as a black box on the files `crates/pieria-ac3/tests/files/make.sh` makes, on
longer encodes made the same way, and on streams from the crate's own test frame writer, and by
reading the streams back with `pieria-ac3`. `docs/observations/ac3-decoding.md` covers what the
two formats share.

## The encoder: `eac3`

- Every frame is an independent substream 0 of six blocks: no dependent substreams, no other
  programmes, no frames of one, two or three blocks, and no reduced sample rates. Layouts end at
  5.1: given 7.1, it writes a 5.1 downmix.
- Exponent strategies come once per frame (`expstre` 0), as one of table E.1.9's 32 codes per
  channel; coupling is in use in every block or in none.
- `dithflage` is 0, so every channel of every block takes dither; `blkswe`, `bamode`,
  `frmfgaincode`, `dbaflde`, `skipflde`, `transproce` and `spxattene` are 0, and the SNR offsets
  come once for the frame (`snroffststr` 0).
- No adaptive hybrid transform (`ahte` is 0), no spectral extension and no enhanced coupling, at
  any bit rate tried from 24 to 1024 kbit/s, with or without `-channel_coupling`, though every
  frame's exponent strategies would let it use the transform.
- No mixing or informational metadata and no additional information by default.

So the crate's `craft` example clears dither in copies of ffmpeg's streams for the references
(setting `dithflage` and a zero `dithflag` for each channel, the frame grown by the words that
takes), and the tests' writer makes what the encoder doesn't: frames of one to three blocks,
dependent substreams, other programmes, every kind of metadata, block switching, per-block
exponent strategies, the default coupling band structure, reduced rates, the adaptive hybrid
transform, spectral extension and enhanced coupling.

## The decoder: `eac3`

**Agreement.** With dither off on both sides, ffmpeg's output and `pieria-ac3`'s differ by up to
1.06e-5 on ffmpeg's encodes, 1.01e-5 over three minutes of 5.1 at 640 kbit/s, and 7.15e-6 on
the writer's frames, the grid of 2^−23 ffmpeg holds coefficients on, as with AC-3.

**What it reads as the annex does.** Frames of one, two and three blocks; `mixdef` 3's mixing
data, whose 2 to 33 bytes `mixdeflen` gives (E.1.3.1.22), counted from after `mixdeflen` with
the fill bits; and the default coupling band structure of table E.1.12, indexed by sub-band from
the lowest there can be rather than from `cplbegf`: frames from the writer that rely on each of
these decode in ffmpeg as in `pieria-ac3`.

**Dependent substreams.** ffmpeg decodes independent substream 0 with a dependent substream that
replaces the surround channels and adds the back pair as 7.1, in its own channel order (left,
right, centre, LFE, back left and right, side left and right).

**Dynamic range in a programme of substreams.** E.2.8.5 says the last dependent substream's
`dynrng` and `compr` apply to the whole programme and substream 0's are ignored. ffmpeg instead
applies each substream's own: with substream 0 asking for +12 dB and its dependent substream for
−6 dB, ffmpeg's left, centre, right and LFE channels came out 4 times those it decodes with
`-drc_scale 0`, and the four channels of the dependent substream 0.5 times. `pieria-ac3` follows
the annex: all eight at 0.5.

**The adaptive hybrid transform.** ffmpeg decodes it, and the writer's streams use every
high-efficiency pointer and all four gain modes. Taking each block's coefficients back from
ffmpeg's output with the forward transform of 7.2.3, then the six-point DCT across the blocks,
gives each bin's vector or scalars: in mono streams of each gain mode, they match
`pieria-ac3`'s within 4e-7 of a coefficient for every pointer from 1 to 19 but 4. The committed
stereo and 5.1 streams, with the coupling and LFE channels in the transform too, decode to
ffmpeg's output with an SNR of 133 dB. Two differences remain:

- For `hebap` 4, ffmpeg's vector for index *i* is row *i* + 1 of table E.3.4 (checked on 112
  vectors covering all 32 indices), and index 31 gives zeros, so row 0 is out of its reach.
  Table E.3.4 reads the same in v1.2.1 and v1.4.1 of the specification, so `pieria-ac3` follows
  it, and the writer makes a second copy of its streams for the references, with each `hebap` 4
  index one less and never 0.
- In a full-bandwidth channel coded with the transform, ffmpeg fills bins without bits with noise
  though every `dithflag` is 0: its output there changes with `-cons_noisegen`. It doesn't in the
  coupling channel. So the writer's committed streams of the transform are loud enough that
  their full-bandwidth channels have bits in every bin.

**Spectral extension.** ffmpeg decodes it, and agrees with `pieria-ac3` within 1.2e-5 on the
writer's streams whose blending factors leave no noise (`spxblnd` 31 and a last band of two
sub-bands): stereo with rematrixing, which shows both rematrix before the bins are copied up,
and 5.1 with coupling up to where the extension begins, the default band structure and the notch
filter of `spxattencod` 9. With noise, the two decoders' noise differs, as the annex names no
generator; over 2,398 blocks of a mono stream with `spxblnd` 0, the energy of the bins made from
bin 73 to 181 was within 5% between the two, ffmpeg's the higher.

**Enhanced coupling.** ffmpeg refuses it ("Enhanced coupling is not implemented"), so it is
checked only by `pieria-ac3`'s own tests.

**Reduced sample rates.** ffmpeg refuses frames whose `fscod` is 3 ("Reduced sampling rate is
not implemented"), so nothing could be compared. The annex doesn't say which hearing threshold
(table 6.15, by `fscod`) the bit allocation uses at 24, 22.05 and 16 kHz; `pieria-ac3` uses the
one of the rate each halves, indexed by `fscod2`, so a 48 kHz frame relabelled 24 kHz decodes to
the same samples.
