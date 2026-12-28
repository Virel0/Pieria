### Fixed

- A Matroska file cut short, such as a download that stopped, is described by `pieria probe`. It was
  refused when its seek head named cues or tags past the end. Its frames still end in status 5 where
  the file does.
