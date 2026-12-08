Decision: `pieria_aac::ps::mix::Stereo` mixes parametric stereo's two channels as
`docs/observations/aac-ps-mix.md` measured ffmpeg mixing them: the measured mix of each IID and
ICC value pair per band, IPD and OPD smoothed per envelope and turning the mixes, the mixes
moving linearly from the last envelope's within each envelope, from silence at the stream's
start, and the grid, row and history rules ffmpeg keeps, the hybrid bands that start from the
conjugate and the carrying of mixes when the band grid changes included. A frame the reader
refuses passes the mono signal and leaves the mixes, rows, history and decorrelator as they were;
the envelope count later frames start from and the IPD and OPD flag it may change, as
`aac-ps-decode.md` decides.

Frames without parametric stereo data between frames with it mix the last frame again, and a
refusal leaves what the reader says it leaves, as `aac-ps-decode.md` decides; the start of each
frame's mixes follows the envelope row ffmpeg starts it from.

Why: parametric stereo's only definition is a paid standard, so the mixing is measured from the
decoder Melete's jobs ran on (`mp3-and-aac-sources.md`). Following ffmpeg's carried state, quirks
included, is what makes the output match from the first frame: the tests rebuild both of ffmpeg's
channels from Pieria's mono SBR decode within 4.8e-7 of the peak across 22 frames of changing
modes, envelopes and grids.

Date: 2026-12-07
