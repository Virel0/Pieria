### Changed

- `pieria-av1enc`: the arithmetic coder is faster with the same streams. It gives its bytes
  out four at a time, codes a bit at even odds a short way, and updates a CDF without a
  branch: 0.7 to 1.4 % less wall time on 1080p encodes at preset 5 on four threads on
  x86-64, and 1.7 to 3.0 % on one thread on aarch64.
