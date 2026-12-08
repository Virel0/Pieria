### Added

- AAC in LATM, as DVB broadcasts carry it: `pieria_headers::latm` reads LOAS frames and their
  AudioMuxElements as ffmpeg's decoder reads them. The probe names it `aac_latm`, in transport
  streams (stream type 0x11) and in ffmpeg's Matroska `A_MS/ACM` tracks, with profile, rate and
  channels as ffprobe reports them. `pieria-audio`, and so `pieria loudness`, decode it, AAC LC,
  HE-AAC and HE-AACv2. `pieria remux` copies it from Matroska into MPEG-TS segments, byte for
  byte as ffmpeg's HLS muxer does.
  Damaged streams are read frame by frame: a sync word found after damage counts only when
  another follows the frame, an element that doesn't read is stepped over, and a config that
  changes the stream ends the job as unsupported instead of shortening it.
