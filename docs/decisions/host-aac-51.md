Decision: Use `aac51:INDEX` for 5.1 AAC LC on the same [host audio
requests](host-aac.md). Require a selected six-channel 48 kHz TrueHD
stream with an explicit absence of Atmos. Encode at a target average
of 384 kbit/s. The map describes this output. Require a successful
first media request before publishing a playlist.

The decoded bed must supply left, right, centre, LFE and both surrounds
on every block. Keep their levels and reorder the planes for AAC channel
configuration 6, which codes centre, front pair, surround pair and LFE.
Reject missing, duplicated, additional or changing speakers. Never
expand stereo, reduce a 7.1 bed, substitute a different track or fall
back to the stereo preview. The existing cache, time and size limits
apply, with six sample planes in the encoding window.

Why: A player may need AAC while retaining all six speakers. A channel
count alone can also describe a layout with height or extra centre
channels. Decoded speaker positions determine the mapping. This is a
lossy conversion. Keep the original for players that can use TrueHD.

Date: 2026-12-22
