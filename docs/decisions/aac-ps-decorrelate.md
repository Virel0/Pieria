Decision: `pieria_aac::ps::decorrelate` makes parametric stereo's decorrelated signal as
`docs/observations/aac-ps-decorrelate.md` measured ffmpeg making it: every hybrid band and whole
subband up to 22 through a measured all-pass chain turned by its centre's frequency, subbands 23
to 34 delayed by 14 slots and the rest by 1, and a transient gain per parameter band from the
band's power. In the 10- and 20-band split, subband 0's hybrid bands 2 and 5, and 3 and 4, are
one signal, their sum; the 10-band setups track transients in the 20 bands' grid. Tap 4 of the
8-band hybrid prototype, which IID alone couldn't show, is the value decorrelation measured.

Where AudioToolbox differs, in every setup, it follows ffmpeg. The first two frames of a stream,
where the next stage's mixing starts, are not covered here.

Why: parametric stereo's only definition is a paid standard, so the decorrelator is measured
from the decoder Melete's jobs ran on (`mp3-and-aac-sources.md`). The stdlib script fits the
chain to 1.8e-7 of the tone's bin and the transient gain to 4.2e-7 of the peak, and the tests
rebuild ffmpeg's left channel of ICC-7 streams from Pieria's mono SBR decode within 3.6e-7 of
the peak.

Date: 2026-12-07
