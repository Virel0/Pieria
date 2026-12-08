Decision: `pieria-aac` decodes AAC LC from the tables and behaviour observed in
`docs/observations/aac-tables.md`, `aac-syntax.md` and `aac-decoding.md`:

- long, start, short and stop windows in both shapes;
- mid/side, intensity, noise bands, TNS and pulses;
- channel configurations 1 to 7, 11 (6.1) and 12 (7.1, laid out as 7), with each frame's
  channels given in the order it codes them, and configuration 0 by its program configuration
  (`aac-program-config.md`). Configurations 8 to 10, which ffmpeg doesn't decode, and 13 and
  above are refused.

It refuses as unsupported anything it can't decode as observed, so a host can hand the stream
to another tool:

- **HE-AACv2:** parametric stereo, signalled in the setup or found in SBR data. SBR itself
  is decoded (`aac-sbr-decode.md`, `aac-he-signalling.md`); parametric stereo comes later.
- **Other object types**, AAC Main's prediction and AAC SSR's gain control. AAC SSR's object
  type itself, in a config or an ADTS header, decodes as AAC LC's, as ffmpeg decodes it
  (`aac-latm.md`): only frames using gain control are refused.

Where the two decoders differ, Pieria goes this way:

- **Noise bands:** each channel draws its own noise, as ffmpeg does, with Pieria's own random
  generator, since only the noise's energy is measured. AudioToolbox gives a pair's two
  channels the same noise.
- **Intensity under an M/S mask of 2** is negated as if every band were flagged, as ffmpeg does.
  AudioToolbox doesn't negate it.
- **A scale factor outside 0 to 255** makes the frame invalid, as ffmpeg refuses it.
  AudioToolbox decodes it.
- **Configuration 4** is decoded as ffmpeg decodes it. AudioToolbox decodes nothing there.
- **7350 Hz** is decoded with the tables measured from ffmpeg's decoder alone, as AudioToolbox
  refuses the rate: the same bands and TNS reach as 8000 Hz.
- **Coupling channels**, which neither encoder wrote, are decoded as ffmpeg decodes them
  (`aac-coupling.md`). AudioToolbox decodes nothing from streams that carry them.

Intensity bands in a pair without a common window, which neither encoder wrote and no decoder
was measured on, stay silent. An intensity position or noise energy outside -512 to 512 also
makes a frame invalid: no decoder was measured there, and the limit keeps such levels finite.
A frame that doesn't decode leaves the decoder as it was, so the next frame overlaps with the
last good one. The decoder shares Vorbis's inverse MDCT (`pieria-vorbis`), the same transform
unscaled.

Why: AAC's only definition is a paid standard, so the decoder is built from what was observed
(`mp3-and-aac-sources.md`). It refuses what it can't decode as the two decoders do, rather than
guessing. Where they differ on something real encoders write, it follows the reading that fits
the rest of the observations. A mask of 2 flags every band for mid/side, so intensity takes it
the same way. Independent noise in each channel is what a stereo noise band is for. Elsewhere it
follows ffmpeg, whose decoder Melete's jobs replace, and which doesn't refuse the files.

Date: 2026-12-05
