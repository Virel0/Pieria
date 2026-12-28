### Added

- `pieria-hevcenc`: encoding H.265 on the processor at a constant quantiser, for servers
  without a usable GPU: I, P and B pictures in the Main and Main 10 profiles, on any number of
  threads with the same bytes. The command line doesn't use it yet.
- `pieria-videnc`: what the video encoders on the processor share.
