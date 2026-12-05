Decision: Pieria decodes Vorbis with its own code, written from Xiph's Vorbis I specification, in
`pieria-vorbis`. It reads the three headers and takes everything the setup header can describe:
codebooks with lookup types 1 and 2, floors 0 and 1, residues 0, 1 and 2, mappings with
submaps and coupling, and modes of either block size, with the window shapes between short and
long blocks. A packet decodes to the samples from the middle of the block before to the middle
of its own, planar `f32` in the specification's channel order, nothing for the first packet.

The setup header is checked as it's read: a sync pattern, type or reserved field out of place, a
codebook whose codewords overfill or underfill the tree (one used codeword must have length 1, as
the errata asks), a floor with more than 65 points or two at one position, and a reference to a
codebook, floor, residue or mapping that isn't there make the stream undecodable. Codebook
entries and their vectors count against the limits before they're allocated, and a header that
promises more values than its bits can hold is refused before reading them. An audio packet that
isn't audio, names a mode that isn't there or ends before its window flags is an error the caller
can skip, leaving the overlap as it was; a packet that ends in its floors gives silence, and one
that ends in its residue gives what it held, as the specification says.

Inverse coupling follows the specification's test of the magnitude: greater than zero, so a
magnitude of exactly zero takes the other branch, as libvorbis's decoder does; ffmpeg's decoder
treats zero as positive, which changes the decode of streams its own encoder writes
(`docs/observations/vorbis-decoding.md`). Floor 1's decibel table is worked out from the formula
its printed values follow, rounded as printed. The inverse MDCT is the unscaled transform of the
specification's reference, computed through a complex FFT of a quarter of the block; it gives the
same samples as ffmpeg's decoder to within 2.4e-7 on every libvorbis file checked.

In Ogg, `pieria_vorbis::ogg::each_block` decodes the file's first Vorbis stream and the
Vorbis streams chained after it, passing over other streams. The granule positions trim the
audio as Vorbis I's appendix A says: samples decoded through the first audio page beyond its
granule position are dropped from the start, and samples past the last page's granule position
from the end. When the first audio page is also the last, its shortfall is taken as padding at
the end, as libvorbis takes it. A stream's first page in the middle of another's audio starts a
chained link, the stream before having lost its last page.

On more than one thread (`threads.md`), a reading thread hands the stream's audio packets,
sixteen at a time, to worker threads through `pieria_core::pipeline::ordered`: each packet's
spectra and windowed transform depend only on the packet, so the workers decode them, and the
calling thread overlaps the blocks and trims them in order, giving the same samples, bit for
bit, as one thread. A refused packet is counted where it falls, as on one thread. If the threads
can't start, the calling thread decodes the stream alone.

Why: Vorbis is still common in music libraries, and `lewton` failed vetting, so Pieria decodes it
itself; the specification is free and complete. Following the specification and libvorbis where
ffmpeg departs from them keeps Pieria's output what the encoder meant. A packet's transform is most of its cost, and
nothing about it waits on the packet before, so threads take decoding a file below ffmpeg's
time on every machine checked, where one thread was slower on the smaller one.

Date: 2026-12-05
