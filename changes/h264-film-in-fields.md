### Fixed

- `pieria-probe`: H.264 whose headers allow fields but whose first picture is a whole frame, as film
  is often coded, is no longer reported interlaced.

### Added

- `pieria-headers`: `h264::shown_as_fields`.
