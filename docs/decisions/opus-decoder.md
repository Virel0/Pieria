Decision: Pieria decodes Opus with its own code, written from RFC 6716 and the updates of RFC
8251, in `pieria-opus`. RFC 6716 makes its reference decoder's source code (section 8, carried
in appendix A) the normative specification, so the decoder follows that code where the prose
leaves a detail open: the constant tables are copied from it number for number, under the
Simplified BSD notice they came with (`crates/pieria-opus/LICENSE-RFC6716`), and CELT's
arithmetic follows the reference's floating-point build. No other implementation is read.

A `Decoder` takes one Opus stream a packet at a time and gives the packet's audio as one planar
`f32` `FloatBlock` at 48 kHz, full scale at 1, in the channel count asked for: 1 or 2, whatever
each packet codes. A stereo packet decoded to mono is mixed down, without CELT's 180° phase
inversion of intensity-stereo bands, which RFC 8251 (section 10) allows so that the mix doesn't
cancel those bands; a mono packet decoded to stereo is given to both channels. The packet is
split into frames as RFC 6716, section 3 says, with the self-delimiting form of appendix B for
multistream packets; a self-delimited packet must also end within the data, which the
reference's check of the last length doesn't ensure. A packet that breaks section 3.4's rules is
an error the caller can skip. The range decoder (4.1) never fails: past a frame's end it reads
zeros and a value out of range is clamped, as the RFC has it. The range coder's final state is
exposed, so a test can check every frame decoded as it was coded.

CELT frames (4.3) are decoded whole: band energies, allocation, PVQ shapes with time-frequency
changes and spreading, folding (with RFC 8251's change for hybrid frames), stereo,
anti-collapse, the inverse MDCT, the post-filter and de-emphasis, and the band energy cap of RFC
8251. SILK frames (4.2) are decoded whole too, in the reference's fixed-point arithmetic, so
their output is exact: the packet's voice activity and redundancy flags (the redundant frames
are read past, not used), side information, the shell-coded excitation, the line spectral
frequencies and their conversion to a stable filter (with RFC 8251's fixes for wrap-around), long-
and short-term synthesis, stereo prediction and unmixing (with RFC 8251's reset of the stereo
state), and the reference's resampler to 48 kHz (with RFC 8251's buffer fix). Hybrid frames add
CELT above band 17. A switch between modes is smoothed as 4.5 says: the redundant CELT frames,
the cross-fades of 2.5 ms and the concealed transition frame.

A lost packet, or a frame of one byte or less, is concealed with the mode of the frame before.
CELT conceals with noise shaped by the last band energies, fading 1.5 dB then 0.5 dB a frame and
holding the background level after five losses: the reference's simpler concealment, used here
for every loss. SILK conceals with silence, counting the loss so the next frame's filters ease
back in as the reference's do. Concealment isn't normative; pitch-based concealment, SILK's
concealment and comfort noise, and decoding the redundant frames in place of lost ones (forward
error correction) are left out.

A `StreamDecoder` decodes a track as a container gives it (RFC 7845): each packet's streams, all
but the last self-delimited, mapped to the output channels by the header's mapping for families
0, 1 and 255 (5.1.1), in the mapping's order (Vorbis's for family 1); a channel mapped to 255 is
silent, and streams of different lengths in one packet are an error. A packet is split into its
streams' parts before any stream decodes, so a packet that doesn't split is an error no stream
decodes; a stream that fails to decode its part is an error too, after every stream has decoded
its own. `decode_threaded` decodes the streams of a track on several threads at once
(`threads.md`). It applies the header's
output gain and drops its pre-skip from the start, and again after a reset, as 4.6 asks after a
seek. Ambisonics (family 2 and 3) are unsupported. Trimming the padding at a stream's end is left
to the host, which knows it from the container (Matroska's `DiscardPadding`, MP4's edit list),
but for Ogg: `ogg::each_block` reads an Ogg file's first Opus stream and the links chained after
it, each with a decoder of its own, and trims them as ffmpeg does
(`docs/observations/opus-in-containers.md`): the header's pre-skip from the start, and the
stream's last page to its granule position, counted from the page before's. It reads packets and
decodes streams on the threads it is given, through `decode_threaded`. `ts` reads Opus's framing
in transport streams, as the mapping published at opus-codec.org lays it out: each access unit's
control header (its size, its trims, which are read but not applied, and any extension) and the
channel configuration codes ffmpeg writes, 1 to 6 and 8; others are unsupported.

The arithmetic is laid out for speed where the result stays what the reference computes: the
PVQ walk from a codeword index to pulses (4.3.4.2) takes four steps at a time against sums of
the codebook table and uses the reference's closed forms once two dimensions, one pulse or none
are left, decoding exactly what one step at a time does (a test and the `opus_twins` fuzz target
compare the two); the inverse MDCT's FFT splits its 60 times a power of two points as 3 by 5 by
twos and fours, outermost first, and works on four values at a time. The FFT's different order
of operations moves the output by at most 1.8e-7 from the one-at-a-time FFT's.

The 12 test vectors of RFC 8251 are fetched by `crates/pieria-opus/tests/vectors/fetch.sh` into
an ignored folder, pinned by the archive's SHA-256, and checked with RFC 6716's quality measure
(`opus_compare`, reimplemented in the tests) in stereo against the `.dec` outputs and in mono
against the `m.dec` outputs, which leave the phase inversion out.

Why: Melete's audio jobs need Opus decoded, and the crates that decode it failed vetting: one
reads an environment variable and writes files and fails test vector 07, another writes debug
files. Opus is fully specified by free RFCs. Following the normative code where it is the
specification is the only way to decode bit-exactly where the stream depends on it (the range
coder, allocation and PVQ), which the vectors' final ranges confirm; the floating-point build's
arithmetic is what the reference's own float decoder passes the vectors with. Planar `f32` is
what `docs/decisions/pcm-output.md` asks of lossy decoders. Leaving the phase inversion out of a
mono mix avoids holes in bands that intensity stereo codes out of phase, as RFC 8251 explains.
The speed rule (`speed-and-memory.md`) asks for ffmpeg's speed: the walk and the FFT were most of
the decoding time, and a surround track's streams can only all go at once on threads of their
own. Splitting a packet before any stream decodes it, and letting every stream decode its part
when one fails, is what lets one thread and several decode alike.

Date: 2026-12-06
