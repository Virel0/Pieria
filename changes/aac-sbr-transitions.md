### Fixed

- HE-AAC: SBR now decodes as ffmpeg does across header changes, frames without SBR data and
  refused frames that it used to miss: smoothing turned off and on, headers moving the range
  while frames reach past 32, sinusoids and steps across time carried over such headers, a
  transient in a stream's first slots, frames refused while SBR is off or for a noise floor.
