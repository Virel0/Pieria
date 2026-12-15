# PCM in Matroska and Blu-ray streams, as observed

Two details of uncompressed audio in other containers aren't in a free specification Pieria
follows, so `pieria_pcm::tracks` reads them as observed here: whether Matroska's 8-bit
little-endian PCM is signed, and how Blu-ray's LPCM packets lay out their samples after the
header `docs/observations/bluray-lpcm.md` describes.

No specification text was consulted for either. The model that wrote this code may have met
descriptions of them in its training; every rule read is one confirmed below.

## Files observed

- **Matroska:** ffmpeg 9.0.2's muxer, from `pcm_u8`, `pcm_s16le`, `pcm_s24le`, `pcm_s32be` and
  `pcm_f64le` sources.
- **Blu-ray:** ffmpeg 9.0.2's `pcm_bluray` encoder, muxed as Blu-ray transport streams
  (`-mpegts_m2ts_mode 1`), from 16-bit and 32-bit sources, in mono, stereo, 3.0, 4.0, quad,
  5.0, 5.1, 7.0 and 7.1. Each source channel held its own constant level, 1/16 for the first,
  2/16 for the second and so on, so each stored channel shows which source channel it is.

ffprobe and ffmpeg's decoders, used as black boxes, gave each stream's codec and decoded
samples. The packets were taken from the transport packets with a short script, without ffmpeg.

## Matroska

ffmpeg writes `pcm_u8` as `A_PCM/INT/LIT` with a bit depth of 8, and reads that back as
`pcm_u8`: unsigned, 128 for silence, as in WAV. Its decode of such a file matches Pieria's,
taking the bytes as unsigned, byte for byte. No writer was seen to make 8-bit `A_PCM/INT/BIG`,
so Pieria refuses it rather than guess its sign.

## Blu-ray samples

| Observed | Confirmed by |
|---|---|
| samples follow the header, big-endian, 2 bytes for 16 bits and 3 for 24 | the levels read back as 1/16, 2/16… only so, and ffmpeg's decode matches |
| one sample of every stored channel, then the next | the levels repeat with the stored channel count's period |
| an odd count's extra channel comes last and is silent | mono, 3.0, 5.0 and 7.0 store a zero after the source's channels |
| stereo, 3.0, 4.0 and quad keep the source's order | the levels come in the source's order |
| 5.1 is stored as front left, front right, centre, the back pair, then LFE | the source's 5.1 (FL FR FC LFE BL BR) comes as levels 1, 2, 3, 5, 6, 4 |
| 7.0 is stored as front left, front right, centre, side left, the back pair, side right | the source's 7.0 (FL FR FC BL BR SL SR) comes as levels 1, 2, 3, 6, 4, 5, 7 |
| 7.1 is stored as 7.0 is, then LFE | the source's 7.1 (FL FR FC LFE BL BR SL SR) comes as levels 1, 2, 3, 7, 5, 6, 8, 4, at 48, 96 and 192 kHz |

ffmpeg's decoder gives 5.1 back as FL FR FC LFE SL SR, moving LFE back to fourth place, and
7.1 as FL FR FC LFE BL BR SL SR, giving the levels of a 16-bit 7.1 stream back in the source's
order. ffmpeg 9.0.2's encoder writes 7.1 from a 32-bit source, as 24 bits, as silence, so the
24-bit order was observed from ffmpeg's decoder alone: in a 24-bit and a 16-bit 7.1 stream of
its encoder, each stored channel's samples were rewritten to a level of its own, 1/16 for the
first stored channel to 8/16 for the last (`crates/pieria-audio/tests/files/lpcm_levels.py`),
and ffmpeg decoded both alike, as levels 1, 2, 3, 8, 5, 6, 4, 7 in its FL FR FC LFE BL BR SL
SR: the stored order above.

These orders come from one encoder, which wrote what ffmpeg's own decoder expects. They don't
show which speakers a disc's author meant, so Pieria gives the channels in the stored order,
without speakers, and drops only the extra channel.
