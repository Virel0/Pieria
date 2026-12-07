Decision: SBR's filter banks in `pieria_aac::sbr::qmf` are complex modulated banks, 32 subbands
at the core's rate and 64 at the output's, over the one window `sbr_qmf_measure.py` measured,
with the offsets it measured (`docs/observations/aac-sbr-qmf.md`). They compute in `f32`, each
slot directly from its taps; a faster transform can replace that once the decoder's speed is
measured against ffmpeg's.

Why: SBR's only definition is a paid standard, so the banks are measured
(`mp3-and-aac-sources.md`). A complex modulated filter bank is general signal processing, and
the measurements fit that form exactly: with the window and offsets found, the banks give both
decoders' low band and ffmpeg's high band to within the noise of their 32-bit output. The two
decoders' low bands agree with each other to within a few billionths, so there is no difference
to choose between.

Date: 2026-12-06
