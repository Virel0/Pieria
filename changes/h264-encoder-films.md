### Changed

- `pieria-h264enc` takes 7 to 10 % less processor time on films for the same bytes: its deblocking
  filter has vector code, and blocks too close to their prediction for any level to pay aren't
  transformed. `bench/h264_speed.py --films` measures it on two public films.
