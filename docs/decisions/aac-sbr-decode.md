Decision: `pieria_aac::sbr::Element` decodes SBR frame by frame for one single channel or
channel pair, with the rules `docs/observations/aac-sbr-decode.md` measured from ffmpeg: values
into levels across frequency and time, a coupled pair's balances, the time grid in slots for
every class, the pointer's transient and middle noise border, the gain cap, overflowing levels
(a coupled pair's at twice the energy, before the balance), subbands no copy reaches starting
empty each frame, nothing at or above a narrowed range's end playing past the last frame's
reach, the two high-band buffers that take turns, what carries across header changes, frames
without SBR data and refused frames, and after a refused frame or one without SBR data, the core
alone at twice its rate until the next header. Bytes that aren't SBR data, which `Decoder` never
passes on, refuse the frame the same way. `Decoder::new_sbr` decodes a stream known to carry SBR
(channel configurations 1 and 2); `Decoder::from_config` and `Decoder::from_adts` find SBR in a
stream's setup or first frame (`aac-he-signalling.md`).

Inverse filtering is decoded as `aac-sbr-invf.md` measured it: each copy's source subband is
whitened by its two-tap prediction over the frame's slots, at the chirp factor of the noise band
the copy lands in, and the factors step from frame to frame toward the targets the modes set
(`sbr_invf.rs`). A frame's modes count as soon as its data reaches them, even when the frame is
refused for something after them; headers start nothing again, and noise bands a header leaves
out keep their state for when one brings them back. A fill element that ends too early is read
on into the END element's ones and the zeros after them, as ffmpeg reads on; the modes and grids
read there count. A prediction with a coefficient of size 4 or more is dropped, and predictions
are worked out in 64-bit floats, which ffmpeg's output for very quiet subbands needs. Where
the prediction is nearly singular, as for a core of a few pure tones repeated frame after
frame, ffmpeg's result rests on its rounding and isn't matched; the decoder keeps the same rule
there. A silent subband gets no prediction, so no division by zero reaches the output.

Since 2026-12-08 the decoder also keeps ffmpeg's state where it shows across header changes
(`aac-sbr-decode.md`, the rules marked *later*): the smoothing's history as ffmpeg's array by
slot holds it, by subband from the range's first and kept across headers; the steps across
time in a row per envelope; sinusoids carried by the subband they sit in; the buffers' slots
below a range's first subband left as they were; and what refused frames leave. Those were the
header resets the decoder used to miss.

Where ffmpeg's output wasn't matched, the decoder keeps the rule that matched everywhere else:
steps across time right after a frame refused for a level below 0, and the subband just past
a narrower range's end showing in a later gap (`aac-sbr-decode.md`, "What doesn't match"). A
level that overflows takes the energy floor, as ffmpeg's output showed. Where ffmpeg's output
was found to rest on its own rounding (a nearly singular prediction, copies of silent sources
raised by large gains: `aac-sbr-invf.md`, `aac-he-signalling.md`), the decoder keeps its
rules and isn't fitted to it. AudioToolbox wasn't compared at this stage.

Why: SBR's only definition is a paid standard, so its decoding is measured
(`mp3-and-aac-sources.md`). The rules reproduce ffmpeg's output within 1e-5 of the peak over
the fourteen test streams, every frame (6.7e-6 at most), and the decoder's state is fixed in size:
nothing it allocates is sized from the stream (`hostile-input.md`), and the `sbr` fuzz target
runs frames through the whole decode with the state carried.

Date: 2026-12-07
