Decision: `pieria_aac::ps::hybrid` splits the lowest QMF subbands into parametric stereo's
hybrid bands and joins them back as `docs/observations/aac-ps-hybrid.md` measured ffmpeg doing
it: filters of 13 slots turned from five measured prototypes, one split shared by the 10- and
20-band setups and one for 34 bands, and the parameter band each hybrid band and each other
subband follows. A frame's split needs its split subbands from 6 slots before it to 6 after it;
the caller gives them, the core's lookahead holding the next frame's.

Where AudioToolbox differs, in the 34-band setups, it follows ffmpeg. Tap 4 of the prototype the
10- and 20-band setups share with 8 hybrid bands can't be observed through parameters applied
per band, so it is 0 in the split's table; decorrelation, which treats two pairs' bands apart,
measured it (`aac-ps-decorrelate.md`).

Why: parametric stereo's only definition is a paid standard, so the split is measured from the
decoder Melete's jobs ran on (`mp3-and-aac-sources.md`). The stdlib script fits every tap from
ffmpeg's output to 1e-7 of the largest bin, and the tests rebuild ffmpeg's two channels of IID
streams from Pieria's mono SBR decode within 3.8e-7 of the peak.

Date: 2026-12-07
