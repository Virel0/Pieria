Decision: `pieria-aac` decodes coupling channel elements as ffmpeg decodes them
(`docs/observations/aac-coupling.md`):

- **Dependent elements** add their spectrum, through their own TNS, to each target channel's,
  line for line in the target's units, at each gain list's gains: after M/S and intensity, and
  before the target's TNS or after it as the element's domain flag says.
- **Independent elements** add their own decoded output, through their own windows and
  overlap, to each target channel's output, at the list's one gain.
- **Gains** follow the measured law, 2^(-v 2^s / 8), common or per band, with the sign rule
  for per-band gains. A gain past 2^48 makes the frame invalid, and so does a frame whose
  spectra, coupling and TNS done, have a line past 2^64: ffmpeg's output there is no audio, and
  past `f32`'s range it holds infinities and NaNs. Within both bounds every sample is finite,
  whatever the number of elements.
- **Targets** the program doesn't have are stepped over, their gain lists read, as ffmpeg steps
  over them.
- **Invalid:** an element whose tag the program in force doesn't list (with a channel
  configuration, any element), and an element twice in a frame, as ffmpeg makes both an
  error; and a frame without every element its program lists. ffmpeg adds a missing element as
  the last frame had it, which no encoder can mean, so Pieria treats it as it treats a frame
  without one of its channels.
- **Changes of layout:** an element goes on, with its own overlap, through a program that names
  the same channel elements and keeps its tag, whatever speakers it gives them, as ffmpeg's
  output went on. A layout without coupling elements gaining them, the configuration's
  between programs in frames among them, starts them as a stream's start does, as ffmpeg's did.
- **Refused:** a change of a layout with coupling elements to other channel elements, or to one
  without one of its coupling elements, once the frame that brings it decodes. ffmpeg's output
  after the first followed no rule found, and after the second it went on adding the elements
  the layout no longer has. As with SBR and a program, the whole stream is refused, for a host
  to hand on, and a frame that doesn't decode is damage, stepped over, the layout kept.
- **Channel counts** leave coupling elements out, in `pieria-headers` and the probe, as ffprobe
  counts them.

Why: Melete's jobs ran on ffmpeg, so a stream that ffmpeg decodes with coupling elements should
decode to the same samples. The paid standard isn't used (`mp3-and-aac-sources.md`); ffmpeg's
behaviour was observed instead. AudioToolbox decodes nothing from such streams, so ffmpeg alone
is followed, as for program configurations. Where ffmpeg's output depends on stale state or
overflows, Pieria makes the frame invalid or refuses the stream rather than copy it.

Date: 2026-12-07
