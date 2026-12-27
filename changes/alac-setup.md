### Fixed

- ALAC probes read the sample rate, bit depth and channels from the codec setup in MP4, QuickTime and Matroska. A 96 or 192 kHz track could appear as 48 kHz. Recognized channel orders now include a speaker mask.
