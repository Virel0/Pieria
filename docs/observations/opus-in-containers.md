# Where ffmpeg starts and ends Opus audio in each container, as observed

Opus always comes with a pre-skip: the samples at the start of the decoded stream that are the
encoder's delay, not audio (RFC 7845, section 4). Each container says where the audio starts and ends
in its own way, and ffmpeg doesn't read them all as their specifications do. What follows was
learned by running ffmpeg 9.0.2 as a black box, its source unread, and is what `pieria-audio`
follows so that `pieria loudness` measures the samples ffmpeg's filters take.

## How it was run

Files came from ffmpeg's `aevalsrc` source through its `libopus` encoder (stereo at 96 kbit/s,
0.2 s, and a 3 s file for Ogg's pages) and its Ogg, Matroska, WebM, MP4 and transport stream
muxers, and from those copied into each other with `-c copy`. Samples were counted from
`ffmpeg -c:a opus -i FILE -map 0:a:0 -f f32le -`, ffmpeg's own decoder, which is also the one it
picks for Opus by default. Files were then changed by hand: Ogg granule positions and header
fields rewritten with their pages' CRCs made again; Matroska's CodecDelay changed in place, or
hidden by giving its element an unknown ID; the `OpusHead` and `dOps` pre-skip changed; MP4 edit
lists changed in place, or removed by renaming the `edts` box.

The stereo file's 11 packets hold 960 samples each, 10,560 in all; the encoder's pre-skip is
312 samples and the input 9,600.

## Ogg

| Change to the file | Samples decoded |
|---|---|
| None | 9,600 |
| Pre-skip 500 in the header (3 s file) | 143,812, against 144,000 |
| Last granule position 1,000 lower (3 s file) | 143,688 |
| Last granule position 300 lower (3 s file) | 143,700 |
| Last granule position 2,000 higher (3 s file) | 144,648 |
| First audio page's granule position 2,880 lower, or 2,000 higher (3 s file) | 144,000 |
| The page before the last 2,000 lower (3 s file) | 144,648 |
| The page before the last 500 higher (3 s file) | 143,688 |
| No last page (3 s file) | 143,688 |
| One audio page, its granule position 1,500 lower | 8,100 |

So ffmpeg drops the header's pre-skip from the start and ignores the first audio page's granule
position, which RFC 7845 (section 4) says should trim the start when it is lower than the
page's samples. At the end it cuts the stream's last page alone: the page's samples are counted from the
page before's granule position (0 if it is the first audio page), and those past the last page's
granule position are dropped, never more than the page holds. A stream without its last page
keeps everything. In the 3 s file, the last page held one packet after a page ending at 144,000,
which is why a granule position 1,000 lower drops that one packet's 960 samples and no more.

A chained file, the stereo file followed by the 3 s one, decoded to 153,600 samples: each link's
pre-skip and end were applied. ffmpeg keeps its decoder's state from one link to the next, so
samples within the second link's first 13,058 differ from the same file decoded alone, by up to
1.0. Pieria starts each link with a new decoder, as each link of a chain is a stream of its own,
and gives the link as decoded alone.

## Matroska and WebM

ffmpeg writes the pre-skip as the track's CodecDelay (6.5 ms for 312 samples) and the padding at
the end as the last block's DiscardPadding, and drops both, as for other codecs
(`audio-decoding.md`). With the CodecDelay changed:

| Change to the file | Samples decoded |
|---|---|
| None | 9,600 |
| Pre-skip 500 in `OpusHead` | 9,600 |
| CodecDelay 2 ms (96 samples) | 9,816 |
| CodecDelay 0 | 9,600 |
| CodecDelay 0, pre-skip 500 | 9,412 |
| No CodecDelay | 9,600 |
| No CodecDelay, pre-skip 500 | 9,412 |
| No DiscardPadding | 10,248 |

So ffmpeg drops the CodecDelay where it isn't 0, and the header's pre-skip otherwise, never
both. WebM behaves the same.

## MP4

ffmpeg writes an edit list that starts at the pre-skip and lasts as long as the input, and a
last sample whose duration in the tables is the pre-skip, not the 960 samples it holds:

| Change to the file | Samples decoded |
|---|---|
| None (edit from 312 for 9,600) | 10,248 |
| Pre-skip 500 in `dOps` | 10,248 |
| Edit from 1,000 | 9,560 |
| Edit lasting 5,000 | 5,000 |
| Edit from 100, lasting 5,000 | 5,000 |
| No edit list | 10,248 |
| No edit list, pre-skip 500 | 10,060 |

So ffmpeg starts at the edit's start where there is an edit list and after the `dOps` pre-skip
where there isn't. At the end it cuts as it cuts the codecs other than AC-3, E-AC-3, AAC and MP3
(`audio-decoding.md`): samples that start after the edit's end are left out, and the part of the
last one past it, by the tables' times, is dropped. Its own files keep the whole last packet,
648 samples of padding, as the tables give that packet a duration of 312 that ends at the edit's
end.

## Transport streams

ffmpeg writes stream type 0x06, a registration descriptor `Opus`, and an extension descriptor
(tag 0x7F) of extension tag 0x80 holding a channel configuration code: 1, 2, 3, 4, 5, 6 and 8
for those channel counts, written for libopus's mappings of each. Before each access unit comes
a control header with a start trim on the first (312) and an end trim on the last (648). ffmpeg
refused to write libopus's 6.1 (five streams, two coupled), and wrote code 0xFF with nothing
after it for mapping family 255, warning that it can't.

ffmpeg decodes every sample of every access unit, 10,560 for the stereo file: the trims aren't
applied. Pieria doesn't apply them either.

## Decoders and loudness

On these files Pieria's samples are within 3.1e-6 of ffmpeg's `opus` decoder for every stream of
one or two channels, and within 1.8e-5 of its `libopus` decoder (whose output sits on a 16-bit
grid) everywhere. On surround and mapping family 255 tracks, ffmpeg's `opus` decoder differs from
its `libopus` one by up to 0.075 on the mono streams after the first, which Pieria doesn't
follow. ffmpeg gives a track of mapping family 255 an unknown channel layout, and its `ebur128`
filter then counts every channel at weight 1; Pieria names no speakers for those channels, and
`pieria-loudness` weighs three or more unnamed channels as ffmpeg's default layout for their
number, so on a four-channel track of family 255 the two measured -7.29 and -7.58 LUFS. Two
channels count alike either way.
