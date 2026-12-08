Decision: `pieria-aac` decodes streams whose channel configuration is 0 by their program
configuration, from the AudioSpecificConfig or from a frame, as ffmpeg decodes them
(`docs/observations/aac-program-config.md`):

- **Channels and speakers.** The channels come in the order the program lists them: front,
  side, back, low-frequency. `pieria_aac::Program` gives each the speaker ffmpeg names, for the
  programs ffmpeg lays out by position: a front centre, one or two front pairs, one side pair,
  one or two back pairs, a back centre and up to two LFEs, by the observed rule.
  `pieria-audio` maps those names onto its speakers as it maps the channel configurations': a
  side or back pair alone is the surrounds, both together the side and rear surrounds.
- **Refused:** programs the rule doesn't lay out, for which ffmpeg gives its default layout for
  the count, an unnamed order, or fewer channels than the program lists, and programs that name
  an element twice. Before any layout this refuses the whole stream. Once a stream has a
  layout, such a program in a frame makes that frame invalid, as damage can make one.
- **Invalid:** a program without channels. ffmpeg decodes nothing by one in a config, and makes
  a frame with one an error, so it's damage, wherever it is. The probe leaves the channel count
  to the container then, as ffprobe does.
- **Profile and rate** are read past in a config as in a frame, by `pieria-headers` too, as
  ffmpeg decodes whatever they say.
- **Frames' elements** find their place by kind and tag, in any order. A frame without every
  element stays invalid, as with a channel configuration, though ffmpeg decodes one. An element
  the program doesn't name makes the frame invalid, as ffmpeg makes it an error.
- **Programs in frames.** A frame's first program, before its channels (data elements and fill
  elements without SBR data may come first), lays out that frame, and the ones after it once
  that frame decodes. A frame that doesn't decode leaves the layout as it was, so damage that
  reads as a program can't change the channels of the rest of the stream: ffmpeg let a damaged
  frame's stereo program turn the rest of a hexagonal stream into stereo, and Pieria keeps the
  six channels. A later program in the same frame is read past when the frame's layout has
  more than 8 channels, and makes the frame invalid otherwise, as ffmpeg does. An ADTS header
  with a channel configuration lays each frame out by it again. With configuration 0, frames
  before any program are invalid.
- **Changes.** The n-th element of each kind keeps the transform overlap the n-th element of
  that kind left, kept while a layout lacks it, as ffmpeg keeps it. The decoder's blocks change
  their channel count with the program.
- **SBR** is decoded under a program of one single channel or one pair, in a config or in
  frames, as under configuration 1 or 2: ffmpeg's samples were the same. A mono core gives two
  channels, the front pair, as ffmpeg names them stereo. SBR starts only once a layout says
  which: a config that signals SBR with configuration 0 and no program is refused, and an
  ADTS stream's first frame decides with its own program. A later program that names the
  same kind of element lets SBR go on, as ffmpeg's output went on. Refused as unsupported,
  for a host to hand on: SBR under a program of more elements, and, once SBR is decoded, a
  frame that decodes whole with a program that changes the kind of element. So is the frame
  that brings a program in an ADTS stream of a mono core under configuration 1: ffmpeg's
  samples went wrong for the frames after it, where the next header laid them out by the
  configuration again. Raw frames, and ADTS frames without a program, decode on. SBR starts
  only once nothing else in its first frame can fail: a frame that doesn't decode is damage,
  stepped over with the layout and SBR as they were, whatever program it seems to hold, so the
  block size never disagrees with the layout. The probe reads a config's first frame by the
  config's program, and describes such streams as ffprobe does, but for parametric stereo
  (`aac-he-signalling.md`).

Why: Melete's jobs ran on ffmpeg, and its encoder writes a program for 2.1, quad, hexagonal,
6.1, 7.1 (wide) and octagonal, in MP4 and Matroska configs and in the first ADTS frame, so
these streams must decode to the same channels with the same speakers. The paid standard isn't
used (`mp3-and-aac-sources.md`); ffmpeg's behaviour was observed instead. AudioToolbox refused or
reordered several of these layouts, so ffmpeg alone is followed, as for configuration 4.
Programs ffmpeg lays out by its default or by dropping channels give no speakers worth copying,
and refusing them lets a host hand them on.

Date: 2026-12-07
