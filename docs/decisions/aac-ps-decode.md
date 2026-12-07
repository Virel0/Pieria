Decision: `pieria_aac::Decoder` decodes HE-AACv2: a mono core with SBR gives two channels,
made by parametric stereo (`pieria_aac::ps::channels::Channels`) where the SBR data carries it
and the same in both where it doesn't, as `docs/observations/aac-ps-decode.md` measured ffmpeg
decoding them. A frame whose SBR data has no parametric stereo data mixes the last frame again,
starting from the envelope row ffmpeg starts it from; a refused frame and the frames without
data after it pass the mono signal, while the headerless frames after a refusal are read by the
header before it for what they leave; both channels end at the frame's SBR range. A config
whose parametric stereo flag is clear gives one channel, as ffmpeg gives it.

Where AudioToolbox differs, it follows ffmpeg. One of 120 random plans of crafted frames still
differs from ffmpeg, from a header that keeps IPD and OPD on after a long history; real
encoders' streams weren't seen to come near it.

Why: Melete's jobs ran on ffmpeg, so an HE-AACv2 stream must decode to the same two channels
there, and parametric stereo's only definition is a paid standard
(`mp3-and-aac-sources.md`). Following ffmpeg's carried state, quirks included, is what makes
whole streams match: AudioToolbox's HE-AACv2 files within 7.4e-6 of ffmpeg's peak, the crafted
streams within 1e-6. Until now such streams were refused.

Date: 2026-12-07
