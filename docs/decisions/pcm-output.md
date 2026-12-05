Decision: Pieria's audio decoders hand out decoded audio a block at a time, as the codec
decodes it: a FLAC frame, a read of a PCM file, later an AC-3 or AAC frame or an Opus packet. A
block is planar (each channel's samples together) and borrowed from the decoder, which reuses its
buffers for the next block. Lossless codecs (FLAC, then ALAC, WavPack, PCM and TrueHD) give each
sample as an `i32` at the stream's bit depth, from −2^(bits − 1) to 2^(bits − 1) − 1, with the bit
depth beside it; the block offers `interleave` for writing PCM out and `channel_f32` for analysis,
which scales to −1 to just under 1. Lossy codecs will give planar `f32` samples in that range,
the form their transforms produce. Float PCM (WAV and AIFF-C float, 32 and 64 bits) is given in
that same `f32` form, unscaled, so samples past full scale stay as they are; 64-bit samples are
rounded to the nearest `f32`. Both block types, `Block` and `FloatBlock`, are in
`pieria_core::audio`, shared by every decoder; FLAC's MD5 of a block stays in `pieria-flac`, as
the `BlockMd5` trait.

Why: Planar is how FLAC and the transform codecs produce audio, channel by channel, so no
decoder pays to interleave what a loudness or analysis job would split apart again; jobs that
write PCM interleave once, at the end. `i32` holds every lossless sample exactly, 32-bit FLAC
included, where `f32` holds only 24 bits; exact samples are what an MD5 check, a lossless
conversion and a comparison with ffmpeg need, and turning them into floats for analysis costs
one multiply. Float PCM isn't integer audio: turned into `i32` it would lose samples past full
scale, which float files may hold, and the fine steps near silence a float keeps, so it goes
out as floats. `f32` holds 32-bit float files exactly; a 64-bit file keeps 24 bits of precision,
more than any converter delivers, and every job downstream takes `f32`, so a third block type
for the rare 64-bit file isn't worth its cost. Lending the block instead of allocating one keeps
decoding to one block's memory.

Date: 2026-12-05
