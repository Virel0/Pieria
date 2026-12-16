### Added

- `pieria-dts` decodes XBR, the DTS-HD extension substream's extra resolution for the core's
  channels and those XCH and XXCH add, so `pieria-audio` decodes DTS-HD High Resolution streams
  with XBR rather than refusing them.
- `pieria_dts::FixedDecoder` decodes the core's XCH, XXCH and XBR extensions in fixed point, so
  DTS-HD Master Audio over a core with them decodes bit for bit; over X96 it is still refused.
