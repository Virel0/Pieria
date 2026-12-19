Decision: Pieria reads Ogg with its own code, written from RFC 3533, in `pieria-ogg`. A page is
taken only when its capture pattern, version 0 and CRC (polynomial 0x04C11DB7, unreflected, from
zero, over the page with its CRC field zeroed) all check out; anything else is skipped up to the
next capture pattern that starts a sound page, and the bytes skipped are counted. Packets are put
together per logical stream across pages, any number of streams side by side and chained links
one after another; a first page of a serial number seen before starts that stream afresh. A
packet that loses a page, by a gap in its stream's sequence numbers or a page that continues
nothing or fails to continue an open packet, is dropped and counted, never handed out
incomplete. A packet may be as long as one allocation the limits allow, and the streams open at
once as many as one table may hold. A packet's granule position is its page's, given only to the
last packet that ends on the page, as the RFC defines it.

Seeking is by bisection over byte offsets to the last page of a stream whose granule position is
below the target, from which the reader resumes; a stream's length comes from the last page with
a granule position, found by reading back from the end a stretch of two pages' length at a time;
where a chained link ends is found by bisection on its streams' serial numbers. The codec of a
stream is told from its first packet: Vorbis, Opus, FLAC, Speex and Theora by their signatures.

The probe describes an Ogg file's first link: each stream's serial number as its ID, its codec,
and for Vorbis, Opus and FLAC the details of their first header packet; Speex is named only,
Theora is named but given as neither audio nor video, as its header isn't read. Ogg has no
default flag, so no stream is default, as ffprobe reports. A stream's language and title are
its own `LANGUAGE` and `TITLE` comments, from the comment header that follows its first packet,
which ffprobe gives as the stream's tags; `und` and an empty language are none. The file lasts as long as its links
added up, each as long as its longest stream: a stream's last granule position over its sample
rate, less Opus's pre-skip, which RFC 7845 (4) excludes and ffprobe includes (see
`docs/observations/ogg-probe.md`). Opus's pre-skip is given as the stream's encoder delay, from
its identification header, in every container. The start time is ffprobe's: an Opus stream's first
audio page's granule position less the samples of the packets that end on it, counted from their
TOC bytes (RFC 6716, 3.1), with the pre-skip kept in, or 0 where that page is the stream's last,
whose granule position may stop short of its packets; FLAC's 0, as ffprobe gives it whatever its
granule positions say; the earliest of the first link's streams. A Vorbis stream's start isn't
given, as its packets' lengths take the modes at the end of its setup header, which the probe
doesn't read; ffprobe gave 1.978667 s for Vorbis moved two seconds on
(`docs/observations/ogg-probe.md`). So a first link holding Vorbis, or another codec, beside
Opus or FLAC has no start either, where ffprobe gives one (0 for Opus and Vorbis grouped from
the start); nor has a file whose Opus granule position doesn't fit a signed count or whose start
doesn't fit in nanoseconds, nor one whose Opus stream's first audio page isn't among its first
256 packets.

Why: Ogg carries Vorbis, Opus and FLAC music, and the `ogg` crate failed vetting, so Pieria's
audio decoders need a reader of their own; RFC 3533 is free and short. Checking every page's CRC
and refusing partial packets keeps damaged data from reaching a decoder, which would turn it into
noise. Reading only the file's start and end keeps a probe of a long file fast, as ffprobe's is,
and a chained file's links, which ffprobe adds up wrongly, are each found in a few reads.

Date: 2026-12-05
