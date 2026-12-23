Decision: Allow [7.1 AAC](host-aac-71.md) for configured progressive
8-bit 4:2:0 SDR AVC in Matroska. Require one consistent pair of
parameter sets, strip exact repeats for avc1, and reject changes.
Require an IDR at each marked random access point. Keep the same
timestamps, range limits and audio requirements as the HEVC option.

Why: MPEG-TS with ADTS cannot signal the chosen speaker configuration.
Use the map and fragment commands only when the player accepts this
combination. A cue may point to an open group of pictures. Check the
map and cuts before advertising native playback and retain an ordinary
playback option. A later unsupported interval still fails as a whole.

Date: 2026-12-23
