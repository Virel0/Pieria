Decision: Accept `aac-mix51:INDEX` and `aac-mix71:INDEX` on the three
[host segment commands](host-aac.md). The number names the input bed.
Require 48 kHz, 16 or 24 bits, an explicit speaker mask and TrueHD
without Atmos or DTS-HD Master Audio without DTS:X. Check the decoded
positions again before mixing. Keep the existing limits on host reads,
decoded samples and the output window. Require an explicit request.
The older `aac:INDEX` keeps its original levels and stream selection.

Use the [normal stereo mix](downmix.md) with centre 1, surround 0.707
and LFE 0.316, scaled together to fit full scale. Encode stereo AAC LC
at a target of 192 kbit/s. Even a 7.1 input then fits in ADTS.

Why: A player that only accepts stereo still needs dialogue and bass
at the levels its host chose. Its mix must agree across seeks and the
host's other routes. This is a lossy listening copy. The host should
keep the original available and use its ordinary route for other
filters, uncertain beds or helpers that refuse the new request.

Date: 2026-12-25
