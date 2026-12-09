#!/usr/bin/env python3
"""Bjøntegaard delta bitrate (BD-rate) of encoder settings against an anchor, from a CSV of
encodes: how many more bits (positive) or fewer (negative) a setting spends, on average, for
the same quality, over the range of quality both reach.

The method is Bjøntegaard's (ITU-T VCEG-M33, 2001) with the piecewise cubic interpolation that
later common test conditions use in place of his single cubic polynomial (VCEG-AL22, 2009):
for each curve, the natural log of the bitrate as a function of quality is interpolated with
monotone piecewise cubic Hermite polynomials (Fritsch and Carlson, 1980), each curve is
integrated over the quality range both curves cover, and the mean gap between the integrals is
turned back into a ratio of bitrates. Quality is SSIM in decibels, -10·log10(1 - SSIM), which
is less usual than PSNR or VMAF for BD-rate.

The CSV has a header row with at least these columns: `input` (the source), `config` (the
encoder setting), `curve` (the points that form one curve, such as `qp`, `cbr` or `vbr`),
`bytes`, `frames`, `fps` (pictures per second, a number) and the SSIM column named by
--metric (a value from 0 to 1). Each (input, config, curve) needs at least two points, and the
anchor's config must have the same inputs and curves. Standard library only, Python 3.9 or
later. It prints one JSON object per input, config and curve, then a summary table.

    python3 bd_rate.py --anchor vulkan-q0 --metric ssim_y_8x8 results.csv
"""

import argparse
import csv
import json
import math
import sys
from collections import defaultdict


def ssim_db(ssim):
    """SSIM as decibels: -10·log10(1 - SSIM)."""
    return -10.0 * math.log10(1.0 - ssim)


def slopes(xs, ys):
    """The derivatives at each knot of Fritsch and Carlson's monotone piecewise cubic: zero
    where the data turns, a weighted harmonic mean of the neighbouring secants elsewhere, and
    a one-sided three-point estimate at the ends, limited so the curve stays monotone."""
    h = [b - a for a, b in zip(xs, xs[1:])]
    delta = [(y1 - y0) / w for y0, y1, w in zip(ys, ys[1:], h)]
    if len(delta) == 1:
        return [delta[0], delta[0]]
    d = [0.0] * len(xs)
    for k in range(1, len(xs) - 1):
        if delta[k - 1] * delta[k] > 0:
            w1, w2 = 2 * h[k] + h[k - 1], h[k] + 2 * h[k - 1]
            d[k] = (w1 + w2) / (w1 / delta[k - 1] + w2 / delta[k])
    d[0] = end_slope(h[0], h[1], delta[0], delta[1])
    d[-1] = end_slope(h[-1], h[-2], delta[-1], delta[-2])
    return d


def end_slope(h0, h1, delta0, delta1):
    d = ((2 * h0 + h1) * delta0 - h0 * delta1) / (h0 + h1)
    if d * delta0 <= 0:
        return 0.0
    if delta0 * delta1 < 0 and abs(d) > abs(3 * delta0):
        return 3 * delta0
    return d


class Curve:
    """log(bitrate) as a monotone piecewise cubic in quality."""

    def __init__(self, points):
        points = sorted(points)
        self.xs = [x for x, _ in points]
        self.ys = [y for _, y in points]
        if any(b <= a for a, b in zip(self.xs, self.xs[1:])):
            raise ValueError("two points have the same quality")
        self.ds = slopes(self.xs, self.ys)

    def __call__(self, x):
        k = max(i for i in range(len(self.xs) - 1) if self.xs[i] <= x or i == 0)
        x0, x1 = self.xs[k], self.xs[k + 1]
        w = x1 - x0
        t = (x - x0) / w
        h00 = (1 + 2 * t) * (1 - t) ** 2
        h10 = t * (1 - t) ** 2
        h01 = t * t * (3 - 2 * t)
        h11 = t * t * (t - 1)
        return (h00 * self.ys[k] + h10 * w * self.ds[k] + h01 * self.ys[k + 1]
                + h11 * w * self.ds[k + 1])

    def integral(self, lo, hi, cuts):
        """The integral from lo to hi. Between neighbouring `cuts` the curve is one cubic, so
        Simpson's rule on each piece is exact."""
        edges = sorted({lo, hi, *(c for c in cuts if lo < c < hi)})
        return sum((b - a) / 6 * (self(a) + 4 * self((a + b) / 2) + self(b))
                   for a, b in zip(edges, edges[1:]))


def bd_rate(anchor, test):
    """BD-rate of `test` against `anchor`, each a list of (quality, bitrate) pairs, as a
    fraction (-0.1 is 10 % fewer bits), with the quality range it was taken over; None where
    the curves share no range."""
    a = Curve([(q, math.log(r)) for q, r in anchor])
    t = Curve([(q, math.log(r)) for q, r in test])
    lo, hi = max(a.xs[0], t.xs[0]), min(a.xs[-1], t.xs[-1])
    if hi <= lo:
        return None, lo, hi
    cuts = a.xs + t.xs
    gap = (t.integral(lo, hi, cuts) - a.integral(lo, hi, cuts)) / (hi - lo)
    return math.exp(gap) - 1, lo, hi


def read(path, metric):
    """{(input, config, curve): [(quality in dB, bits per second), ...]} from the CSV."""
    curves = defaultdict(list)
    with open(path, newline="") as f:
        for row in csv.DictReader(f):
            bits = int(row["bytes"]) * 8 * float(row["fps"]) / int(row["frames"])
            key = (row["input"], row["config"], row["curve"])
            curves[key].append((ssim_db(float(row[metric])), bits))
    return curves


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--anchor", required=True, help="the config the others are measured "
                        "against")
    parser.add_argument("--metric", required=True, help="the SSIM column to use as quality")
    parser.add_argument("results", help="the CSV of encodes")
    args = parser.parse_args()
    curves = read(args.results, args.metric)
    rows = []
    for (source, config, curve), points in sorted(curves.items()):
        anchor = curves.get((source, args.anchor, curve))
        if config == args.anchor or anchor is None:
            continue
        try:
            rate, lo, hi = bd_rate(anchor, points)
        except ValueError as e:
            sys.exit(f"{source} {config} {curve}: {e}")
        row = {"input": source, "config": config, "curve": curve,
               "bd_rate_percent": None if rate is None else round(rate * 100, 2),
               "from_db": round(lo, 3), "to_db": round(hi, 3)}
        print(json.dumps(row), flush=True)
        rows.append(row)
    print()
    print(f"BD-rate against {args.anchor}, quality {args.metric} in dB; negative is fewer bits.")
    print()
    print("| Input | Curve | Config | BD-rate | Over (dB) |")
    print("|---|---|---|---:|---|")
    for r in rows:
        rate = "no overlap" if r["bd_rate_percent"] is None else f"{r['bd_rate_percent']:+.1f} %"
        print(f"| {r['input']} | {r['curve']} | {r['config']} | {rate} | "
              f"{r['from_db']:.2f} to {r['to_db']:.2f} |")


if __name__ == "__main__":
    main()
