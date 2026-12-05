Decision: Pieria's audio decoders hand out decoded audio a block at a time, as the codec
decodes it: a FLAC frame, later an AC-3 or AAC frame or an Opus packet. A block is planar (each
channel's samples together) and borrowed from the decoder, which reuses its buffers for the next
block. Lossless codecs (FLAC, then ALAC, WavPack, PCM and TrueHD) give each sample as an `i32`
at the stream's bit depth, from −2^(bits − 1) to 2^(bits − 1) − 1, with the bit depth beside it;
the block offers `interleave` for writing PCM out and `channel_f32` for analysis, which scales to
−1 to just under 1. Lossy codecs will give planar `f32` samples in that range, the form their
transforms produce. The shared block type moves to `pieria-core` when a second decoder needs it;
until then it is `pieria_flac::Block`.

Why: Planar is how FLAC and the transform codecs produce audio, channel by channel, so no
decoder pays to interleave what a loudness or analysis job would split apart again; jobs that
write PCM interleave once, at the end. `i32` holds every lossless sample exactly, 32-bit FLAC
included, where `f32` holds only 24 bits; exact samples are what an MD5 check, a lossless
conversion and a comparison with ffmpeg need, and turning them into floats for analysis costs
one multiply. Lending the block instead of allocating one keeps decoding to one block's memory.

Date: 2026-12-05
