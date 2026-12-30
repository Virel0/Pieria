Decision: `pieria-ape` decodes Monkey's Audio files (`.ape`) of version 3.93 (2002) and later, at
all five compression levels, with integers of 8, 16, 24 and 32 bits or 32-bit floats, in 1 to 32
channels. It is ported from the maker's decoder (`ported-decoders.md`).

- **Refused**: files older than version 3.93, each compression level of which had a decoder of its
  own that nothing at hand can make test files for. The error says so.
- **Checked**: every frame holds a checksum of its samples. A frame is decoded whole and checked
  before any of it is handed on. One that fails is stepped over, as in FLAC and WavPack files, and
  a file in which every frame fails gives the first one's error. The maker's decoder puts silence in
  its place.
- **24-bit files** of versions 5.01 to 8.51 were written with sums of another width, which the
  file doesn't say. As in the maker's decoder, a frame that fails one way is tried the other;
  the way that worked is then tried first.
- **Threads**: frames, of 1.7 to 27 seconds of CD audio, don't depend on one another, so workers
  decode one each. As frames are large, a worker's result is the packed bytes the checksum is
  of, turned into planar samples a piece at a time once it's handed on, and a thread reads
  the next frame only once there's a buffer to decode it in. The buffers together hold 20 MB,
  or two frames where those take more. A frame that takes more than 64 MB is refused, as anything
  is: at the insane level that is one of more than 28 channels of 16 bits.
- **Seeking**: the file lists where each frame starts, so decoding starts at the frame that holds
  the sample asked for and leaves out what's before it.
- **Channels** are in the order the file has them. The channel mask is that of the WAV header the
  file keeps of the file it was made from; without one, the channel count's usual speakers are
  taken, as for a WAV file.
- **Finding the start and the end**: an ID3v2 tag before the header is stepped over, with zeros
  after it. Tags after the sound aren't looked for, as a frame ends where its samples do.
- **Tags**: `pieria probe` and `--copy-tags` read the APE tag at the end, named as ffmpeg names it,
  and its pictures (`docs/observations/ape-tags.md`). A file without one has the tags of an ID3v2
  tag at its start. An ID3v1 tag alone isn't read, as nothing else reads one yet.
- **Cut short**: `pieria identify` tells a file that ends before its header says, from version
  3.98 on. Older headers don't say how long the frames are.
- **No vector instructions by hand**: the filters are nearly all of the work at the higher levels.
  Written over arrays of sixteen, the compiler turns them into vector code, on a 64-bit Arm
  processor faster than the maker's own. At every level a file decodes in less time than ffmpeg takes
  (`docs/benchmarks/2026-12-29-monkeys-audio.md`).

Why: The format is lossless, so there's one right answer for every file, and the test files check
it: 55 of them, in every level, bit depth and layout the maker's encoder takes, and older versions
made by a small encoder in the tests, as no encoder at hand writes them. The maker's decoder
decodes them all to their sources, and so does ffmpeg the ones it takes: it refuses more than two
channels, 32-bit and float files, and files with an ID3v2 tag. Versions before 3.93 would have
taken as much code again as all the rest, for files older than 2002, with nothing to test it.

Date: 2026-12-29
