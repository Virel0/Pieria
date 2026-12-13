//! Where a window lies in a stream's samples, as ffmpeg's `-ss` and `-t` before `-i` cut one
//! (`docs/observations/pcm-windows.md`): its first sample the one nearest its start (halves
//! up), as many samples as its length makes (rounded the same way); resampled, the output's
//! samples fall on the new rate's steps from that first sample, as many as fit in its length.

/// A second, in nanoseconds.
const SECOND: i128 = 1_000_000_000;

/// Seconds written as a decimal (`12`, `12.5`, `.04`), in nanoseconds; digits past the ninth
/// after the point are dropped. None for anything else, or past `u64`.
pub(super) fn nanoseconds(text: &str) -> Option<u64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if (whole.is_empty() && fraction.is_empty()) || !digits(whole) || !digits(fraction) {
        return None;
    }
    let whole: u64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let mut ns = 0u64;
    for i in 0..9 {
        let digit = fraction
            .as_bytes()
            .get(i)
            .map_or(0, |b| u64::from(b - b'0'));
        ns = ns * 10 + digit;
    }
    whole.checked_mul(1_000_000_000)?.checked_add(ns)
}

/// The sample at `rate` nearest to `ns` nanoseconds, halves up, as ffmpeg rounds a time to
/// the sample its cut starts at.
pub(super) fn nearest(ns: i128, rate: u32) -> i64 {
    let samples = (ns * i128::from(rate) + SECOND / 2).div_euclid(SECOND);
    i64::try_from(samples).unwrap_or(if ns < 0 { i64::MIN } else { i64::MAX })
}

/// The window in a stream's samples at its decoded rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Window {
    /// The first sample kept, on the stream's timeline.
    pub(super) start: i64,
    /// The sample after the last one kept; `None` keeps the rest.
    pub(super) end: Option<i64>,
}

impl Window {
    /// The window from `from_ns` on the stream's timeline, `duration_ns` long (or to the end),
    /// at `rate`.
    pub(super) fn at(from_ns: i128, duration_ns: Option<u64>, rate: u32) -> Self {
        let start = nearest(from_ns, rate);
        let end = duration_ns.map(|d| start.saturating_add(nearest(i128::from(d), rate)));
        Self { start, end }
    }
}

/// Where resampling starts: an input sample before the window's first, so the resampler has
/// the audio before it rather than silence, from which its outputs still fall on the output
/// rate's steps from the window's first input sample, as ffmpeg's do; and how many of its
/// outputs come before the window's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lead {
    /// The first input sample fed, on the stream's timeline.
    pub(super) from: i64,
    /// Outputs before the window's first.
    pub(super) before: u64,
}

/// The least input fed before a window's first sample where the rates allow, in output samples'
/// worth, and at least as many input samples: past the longest the resampler's filter reaches,
/// half an FFT block of at least 1,024 samples a side, so the first outputs are settled.
const LEAD: u64 = 2_048;

/// The [`Lead`] for a window whose first input sample is `start`, resampled from `rate_in` to
/// `rate_out`: a whole number of the rates' smallest common block (`rate_in ÷ gcd` inputs give
/// `rate_out ÷ gcd` outputs) before it, at least [`LEAD`] outputs' and input samples' worth, or
/// none where that block is a second or longer.
pub(super) fn lead(start: i64, rate_in: u32, rate_out: u32) -> Lead {
    let common = gcd(rate_in, rate_out);
    let (step_in, step_out) = (u64::from(rate_in / common), u64::from(rate_out / common));
    if step_in >= u64::from(rate_in) {
        return Lead {
            from: start,
            before: 0,
        };
    }
    let blocks = LEAD.div_ceil(step_in).max(LEAD.div_ceil(step_out));
    let back = i64::try_from(blocks * step_in).unwrap_or(0);
    Lead {
        from: start.saturating_sub(back),
        before: blocks * step_out,
    }
}

/// How many output samples at `rate` a window `duration_ns` long holds: those on the rate's
/// steps from its start and before its end.
pub(super) fn outputs(duration_ns: u64, rate: u32) -> u64 {
    let n = (u128::from(duration_ns) * u128::from(rate)).div_ceil(SECOND as u128);
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_seconds_as_decimals() {
        assert_eq!(nanoseconds("0"), Some(0));
        assert_eq!(nanoseconds("12.345"), Some(12_345_000_000));
        assert_eq!(nanoseconds(".04"), Some(40_000_000));
        assert_eq!(nanoseconds("3."), Some(3_000_000_000));
        assert_eq!(nanoseconds("1.0000000019"), Some(1_000_000_001));
        for bad in ["", ".", "-1", "1e3", "1.2.3", " 1", "99999999999999999999"] {
            assert_eq!(nanoseconds(bad), None, "{bad}");
        }
    }

    #[test]
    fn cuts_where_ffmpeg_was_seen_to() {
        // From docs/observations/pcm-windows.md: 44.1 kHz, `-ss 1.344 -t 4.239` kept samples
        // 59270 to 246210, `-ss 6.516 -t 3.946` from 287356, 174019 of them.
        let w = Window::at(1_344_000_000, Some(4_239_000_000), 44_100);
        assert_eq!((w.start, w.end), (59_270, Some(246_210)));
        let w = Window::at(6_516_000_000, Some(3_946_000_000), 44_100);
        assert_eq!((w.start, w.end), (287_356, Some(287_356 + 174_019)));
        // Halves round up.
        assert_eq!(nearest(7_215_000_000, 44_100), 318_182);
        assert_eq!(nearest(-1, 48_000), 0);
        assert_eq!(nearest(-20_834, 48_000), -1);
    }

    #[test]
    fn leads_keep_the_output_on_the_windows_first_sample() {
        // 44.1 to 8 kHz: 441 inputs give 80 outputs; 26 such blocks give 2,080.
        assert_eq!(
            lead(159_270, 44_100, 8_000),
            Lead {
                from: 159_270 - 26 * 441,
                before: 26 * 80
            }
        );
        // 48 to 8 kHz: 6 give 1.
        assert_eq!(
            lead(196_000, 48_000, 8_000),
            Lead {
                from: 196_000 - 2_048 * 6,
                before: 2_048
            }
        );
        // Rates with little in common: no lead.
        assert_eq!(
            lead(10, 44_101, 8_000),
            Lead {
                from: 10,
                before: 0
            }
        );
    }

    #[test]
    fn counts_the_outputs_a_window_holds() {
        assert_eq!(outputs(4_239_000_000, 8_000), 33_912);
        assert_eq!(outputs(333_300_000, 8_000), 2_667);
        assert_eq!(outputs(0, 8_000), 0);
    }
}
