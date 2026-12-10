Decision: `pieria-subs` decodes picture subtitles (Blu-ray's PGS, DVB's and DVD's) into one
shape, `Picture`: a start, an end or none ("until the next picture"), the size of the video
frame it's placed on, and rectangles of palette-indexed pixels, each with its position, size,
palette of straight-alpha RGBA colours and a forced flag. A picture without rectangles clears the
screen. Each decoder is a struct fed a track's packets in order (`Packet`: a time, an optional
duration from the container, and the bytes) that gives pictures as their display sets complete,
so a long track never has to be held whole. `end_at_next` ends each picture when the next starts,
which a list of cues needs. `Picture::frame` draws one on a transparent frame, a rectangle's
pixels replacing those under it, and `png` writes RGBA as a PNG file whose image data is stored
in uncompressed DEFLATE blocks, with the CRC-32 from `pieria-bits` and Adler-32 from
`pieria-inflate`.

One picture's rectangles together take at most one allocation (`Limits::max_allocation`),
counting a byte a pixel and four a palette entry; a decoder refuses a display set whose picture
would take more. A stream may place one object or region several times, which is valid, so
repeated IDs aren't refused; the byte count is what keeps a few kilobytes of stream from asking
for gigabytes of copies.

Palettes stored as Y′CbCr are turned into RGB by BT.709's matrix above 576 lines of video and
BT.601's up to it, limited range, in fixed point with ten fractional bits: the same colours
ffmpeg gives, exactly, as `docs/observations/picture-subtitles.md` records. A fully transparent
colour is always written as 0, 0, 0, 0.

Why: Melete and Mneme turn picture subtitles into timed images (cues) or draw them over video;
both need the pictures with their times and nothing else. Keeping the palette lets a host
recolour or scale cheaply and keeps pictures a quarter of their RGBA size. Players fed by
ffmpeg today show ffmpeg's colours, and matching them exactly makes every picture comparable
with ffmpeg's pixel for pixel. A stored PNG needs no compressor; subtitle pictures are small, and
a host that keeps them can compress them with its own image library.

Date: 2026-12-10
