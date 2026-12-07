Decision: `pieria_aac::Decoder` decides whether to decode SBR as ffmpeg does
(`docs/observations/aac-he-signalling.md`). It decodes SBR for the whole stream when the
AudioSpecificConfig signals it, by object type 5 or by the sync extension with its flag set. It
steps over SBR data when the sync extension says there is none. When nothing says, as in ADTS
and in a config of the core alone, the first frame that reads decides: SBR if it carries SBR
data, the core alone for the whole stream if it doesn't. `Decoder::output_rate` gives the rate
once known, and each block gives its own rate and length: 2048 samples a channel at twice the
core's rate with SBR.

A mono core with SBR decodes to two channels, the same, as ffmpeg decodes it, unless the config
carries parametric stereo's extension with its flag clear (`AacConfig::ps_extension`). These
are refused as unsupported: parametric stereo, whether the config signals it or a single
channel's SBR data carries it; SBR to a rate other than twice the core's; and SBR with more
than two channels. SBR data shows parametric stereo only once a header lets it be read, so a
stream entered between headers decodes until then, two channels the same, as ffmpeg gives
them; from that frame on every frame is refused, and a caller ends the stream with that error.
The rate and channels of the blocks never change within a stream: `output_rate` keeps the rate
of the blocks already given after a refusal.

Until `pieria-audio` follows SBR's rate and channels in its trimming and speakers, it refuses
every AAC stream whose decoder decodes SBR, whatever the probe reported: at the start when the
config signals SBR, and at the first frame otherwise, raw ADTS included.

`pieria_aac::extensions` tells what a frame's fill elements carry, read by the decoder itself.
`pieria-probe` uses it on the first frame where the config says nothing: SBR as ffmpeg decides
it, at twice the core's rate whatever that rate is, and parametric stereo from the frame's SBR
data. A mono core with SBR is reported as two channels, except behind a config whose parametric
stereo extension says no. Its profile is HE-AACv2 when the config or the first frame shows
parametric stereo and HE-AAC when they show none. When the first frame's SBR data has no header
to read it by, it is ffprobe's: HE-AACv2 where nothing signalled SBR, HE-AAC where the config
did. In ADTS only frames whose header matches the first one's count, as the decoder refuses the
others. Where the decoder can't read the first frame, the last elements of the first 16 frames
tell, as before.

Where ffmpeg differs, Pieria goes another way:

- **ffprobe calls a mono core with SBR behind no signal HE-AACv2** even when its frames carry no
  parametric stereo. Pieria says HE-AAC.
- **ffprobe takes the profile from the first frame it decodes,** so it calls a signalled stream
  whose first frame lacks SBR data LC at the doubled rate. Pieria says HE-AAC, which is how the
  stream decodes.
- **ffmpeg delays the core by 481 samples** when SBR data turns up in a stream it decided to
  decode without SBR. Pieria decodes the core alone, undelayed.

Why: Melete's jobs ran on ffmpeg, so a stream must decode to the same rate, length and channels
as there, and nearly the same samples. AudioToolbox's four HE-AAC test files decode within 3.2e-6
of ffmpeg's peak, in ADTS and behind every config form. The two profile differences report what
the stream holds instead of what ffmpeg assumes before decoding it. The delayed core needs SBR
in a mode no file was seen to use, for streams no encoder was seen to write. Parametric stereo
is the next change: until then a stream that carries it is refused rather than decoded to the
wrong channels.

Date: 2026-12-07
