# DTS:X inside DTS-HD, as observed

DTS:X on Blu-ray rides inside a DTS-HD Master Audio stream. ETSI TS 102 114, the free specification Pieria reads DTS-HD from, doesn't mention it, and no other free specification describes it. So how `pieria-headers` tells it apart was learned by observing files, as written here. No specification text beyond ETSI TS 102 114 was consulted. The model that wrote this code may have met descriptions of DTS:X in its training. The signal read is one confirmed below against independent files and ffprobe's reports.

## Files observed

DTS and DTS-HD files posted for testing and linked from the Kodi wiki's samples page. They aren't in the repository, and only their extension substream headers were compared. ffprobe, as a black box, gave each one's profile:

- **"DTS-HD MA + DTS:X": five files.** They come from at least three encodes: the bits examined below fall into three different patterns, two of them shared by files from the same source.
- **"DTS-HD MA": eleven files.** They cover 4.0, 5.1, 5.1.2 with front or side height, 6.1.1 with overhead or centre height, and 7.1 with side, rear, wide or unspecified surrounds, in raw DTS-HD files, Matroska and a Blu-ray transport stream.
- **Others, for contrast:** two "DTS-HD HRA", one "DTS Express", three core-only DTS and DTS-ES.

## What was observed

Each file's first extension substream header was read field by field, as tables 7-2 and 7-5 to 7-7 of ETSI TS 102 114 lay it out, to the end of its one audio asset descriptor. The specification defines a "Reserved" area after the descriptor's last field, "for extending the information present in the audio asset descriptor", and zero bits that pad the descriptor to a whole byte.

| Files | What followed the descriptor's last field |
|---|---|
| All five DTS:X files | 67 bits, the descriptor 8 bytes longer than the plain files' and the header 40 bytes against 32. The first 11 bits were `00011000000` in every one; later bits differed between encodes |
| All eleven plain Master Audio files | 0 to 4 bits, all zero: only the padding to a byte |

So a lossless asset is read as DTS:X when its descriptor holds at least 64 bits after its last field and they start with those 11 bits. It's read as plain when only the padding is there. Anything else is unknown, and the probe leaves that to ffprobe. Nothing in the 67 bits is interpreted beyond their first 11.

## Found on the way

- **Older descriptors stop early.** In five of the plain files the descriptor ended right after `bDecodeAssetInSecondaryDecoder`, with no `bDRCMetadataRev2Present` flag after it. The reader now reads each of the descriptor's last fields only while the descriptor has bits left, as the specification's own rule of finding the end from the size allows.
- **A wrong reading, corrected before use.** The first version of the scripts read past those descriptors' ends and took the next header's bits for a Rev2 DRC flag with "version 0". Measuring each reading against the descriptor's size showed the mistake.
- **DRC versions without a known layout.** The Rev2 DRC values are read only for version 1, the one the specification's syntax is written for; a descriptor with another version is left unknown.
