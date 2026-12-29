# MPEG-1's video and system stream, as observed

MPEG-1 (ISO/IEC 11172) is a paid standard, which was not read. ITU-T H.262 (02/2000), free from the
ITU, defines MPEG-2 video as an extension of MPEG-1's and lists in its clause D.9 how the two
differ; that gives the video. The system stream, `.mpg` files' packs and packets, and what containers
call MPEG-1 were learned from files ffmpeg 9.0.2 wrote (`-f mpeg`, `-target ntsc-vcd`, and `mpeg1video`
in AVI, Matroska, MP4, QuickTime and transport streams) from generated picture and tone, and
from ffprobe 9.0.2's answers for them and for copies with single codes changed.

## System stream

A start code is `00 00 01` and a byte, as in H.222.0. Every byte of three files was accounted for with
this layout, and every time read by it was one ffprobe gave a packet of the same stream.

| Start code | What follows |
|---|---|
| `BA`, a pack | 8 bytes: the bits `0010`, a 33-bit time packed with marker bits as in a PES header, then a marker, 22 bits of rate and a marker. No stuffing length: the next start code comes at byte 12 |
| `BB`, a system header | 16 bits of length and as many bytes, passed over |
| `BE`, padding | 16 bits of length and as many bytes |
| `B9` | the end; nothing |
| `BD`, `C0` to `EF`, a packet | 16 bits of length, then the header below and the data |

A packet's header, after its length:

- any number of `FF` bytes (up to 16 are read, as no file had more);
- where the next two bits are `01`, two bytes of a decoder's buffer size, not used;
- then `0010` and a time in five bytes, `0011` and two times (the second starting with `0001`), or the
  single byte `0F` for none.

An MPEG-2 packet has the bits `10` there, so the two are told apart packet by packet. There
are no scrambling bits. AC-3 in private stream 1 has DVD's four bytes before it, as in MPEG-2's
streams. The Video CD's file has zeros between packs, up to its sectors' size.

ffprobe counts the last picture of MPEG-1 video for half its length (1.98 s for 60 pictures of 25 a
second whose times are 40 ms apart); Pieria counts all of it.

## Video

The sequence header is MPEG-2's. MPEG-1 has no extension after it, which tells the two apart.
Every rate code gives the rate MPEG-2's does. The aspect code is a pixel's shape instead of
the picture's; ffprobe gives, for a header patched with each:

| Code | Shape | Code | Shape |
|---|---|---|---|
| 1 | 1:1 | 8 | 178:163 |
| 2 | 49:33 | 9 | 54:53 |
| 3 | 64:45 | 10 | 196:201 |
| 4 | 239:182 | 11 | 187:200 |
| 5 | 36:29 | 12 | 200:219 |
| 6 | 32:27 | 13 | 127:147 |
| 7 | 169:151 | 14 | 134:161 |

Codes 0 and 15 have none. ffprobe reports 4:2:0, progressive, one frame held back.

Decoded pictures were compared with ffmpeg's (`-idct faani`): six encodes of plain, noisy, coarse, odd
sized and fast moving pictures were at most 1 level apart, in at most 0.009% of samples, as MPEG-2's are;
and 200 streams of the test writer (`pieria-mpeg2`'s `synth/mpeg1.rs`), which has slices over several rows,
stuffing, vectors in whole samples and levels escaped in both lengths, were the same bit for bit.

One thing differs, so the test writer leaves it out: in a B-picture whose vectors are in whole samples,
ffmpeg moves a skipped macroblock by the last vector taken as half samples, half as far as the
macroblock before it moved. Pieria moves it as far, since a skipped macroblock has the vectors of
the one before (H.262, 7.6.6.4). No encoder at hand writes such vectors, and no other decoder settled it.

## What containers call it

| Container | ffmpeg's name for it |
|---|---|
| AVI | `mpg1`; ffprobe says MPEG-1 for `MPEG`, `mpg2` and `PIM1` too, by the video's own header |
| Matroska | `V_MPEG1`, the sequence header in `CodecPrivate` |
| MP4 | `mp4v` with object type 0x6A |
| QuickTime | `m1v ` |
| Transport stream | stream type 2, MPEG-2's (type 1 is MPEG-1's in H.222.0) |

So in AVI and transport streams the video's own header says which it is, and the name only where there's none.
