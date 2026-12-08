Decision: `pieria_aac::Decoder` decodes HE-AACv2: a mono core with SBR gives two channels,
made by parametric stereo (`pieria_aac::ps::channels::Channels`) where the SBR data carries it
and the same in both where it doesn't, as `docs/observations/aac-ps-decode.md` measured ffmpeg
decoding them. A frame whose SBR data has no parametric stereo data mixes the last frame again,
starting from the envelope row ffmpeg starts it from; a refused frame and the frames without
data after it pass the mono signal, while the headerless frames after a refusal are read by the
header in force, a refused frame's as far as it was read, for what they leave; both channels
end at the frame's SBR range. A config
whose parametric stereo flag is clear gives one channel, as ffmpeg gives it.

Where AudioToolbox differs, it follows ffmpeg. *(2026-12-08)* That includes what ffmpeg does
when it counts a move between the 20- and 34-band grids differently from the grid it mixes:
the decoder counts moves as ffmpeg does, between frames read, and carries the decorrelator's
state into the other split as ffmpeg's arrays hold it. All 120 random plans of crafted frames,
and 200 harder ones, now match ffmpeg within 1.1e-6.

Why: Melete's jobs ran on ffmpeg, so an HE-AACv2 stream must decode to the same two channels
there, and parametric stereo's only definition is a paid standard
(`mp3-and-aac-sources.md`). Following ffmpeg's carried state, quirks included, is what makes
whole streams match: AudioToolbox's HE-AACv2 files within 7.4e-6 of ffmpeg's peak, the crafted
streams within 1e-6. Until now such streams were refused.

Date: 2026-12-07
