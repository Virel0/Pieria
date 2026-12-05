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
  any bit rate tried from 24 to 1024 kbit/s, with or without `-channel_coupling`.
- No mixing or informational metadata and no additional information by default.

So the crate's `craft` example clears dither in copies of ffmpeg's streams for the references
(setting `dithflage` and a zero `dithflag` for each channel, the frame grown by the words that
takes), and the tests' writer makes what the encoder doesn't: frames of one to three blocks,
dependent substreams, other programmes, every kind of metadata, block switching, per-block
exponent strategies, the default coupling band structure and reduced rates.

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

**Reduced sample rates.** ffmpeg refuses frames whose `fscod` is 3 ("Reduced sampling rate is
not implemented"), so nothing could be compared. The annex doesn't say which hearing threshold
(table 6.15, by `fscod`) the bit allocation uses at 24, 22.05 and 16 kHz; `pieria-ac3` uses the
one of the rate each halves, indexed by `fscod2`, so a 48 kHz frame relabelled 24 kHz decodes to
the same samples.
