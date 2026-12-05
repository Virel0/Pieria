//! Times in each format's own notation, held as nanoseconds.

/// Nanoseconds in a millisecond, WebVTT's and SubRip's unit.
pub(crate) const MS: i64 = 1_000_000;
/// Nanoseconds in a centisecond, ASS's unit.
pub(crate) const CS: i64 = 10_000_000;

/// `ns` in whole `unit`s, rounded to the nearest, halves away from zero.
pub(crate) fn round(ns: i64, unit: i64) -> i64 {
    let (whole, part) = (ns / unit, ns % unit);
    if part.unsigned_abs().saturating_mul(2) >= unit.unsigned_abs() {
        whole.saturating_add(part.signum())
    } else {
        whole
    }
}

/// The ASCII digits at the start of `s`, at most `max` of them, as a number, how many there were
/// and what follows; None without a digit.
fn digits(s: &str, max: usize) -> Option<(i64, usize, &str)> {
    let n = s.bytes().take(max).take_while(u8::is_ascii_digit).count();
    let (number, rest) = s.split_at_checked(n)?;
    Some((number.parse().ok()?, n, rest))
}

/// Hours, minutes, seconds and a part of a second in `part_unit`s, as nanoseconds.
fn total(h: i64, m: i64, s: i64, part: i64, part_unit: i64) -> Option<i64> {
    let seconds = h
        .checked_mul(60)?
        .checked_add(m)?
        .checked_mul(60)?
        .checked_add(s)?;
    seconds
        .checked_mul(1_000_000_000)?
        .checked_add(part.checked_mul(part_unit)?)
}

/// A SubRip time, `H:MM:SS,mmm`, after any spaces: one or more digits of hours, one or two of
/// minutes and seconds, then a comma or a full stop and the milliseconds as a whole number (so
/// `,5` is 5 ms, as ffmpeg reads it). The time and what follows it.
pub(crate) fn srt(s: &str) -> Option<(i64, &str)> {
    let s = s.trim_start_matches([' ', '\t']);
    let (h, _, s) = digits(s, 9)?;
    let (m, _, s) = digits(s.strip_prefix(':')?, 2)?;
    let (sec, _, s) = digits(s.strip_prefix(':')?, 2)?;
    let s = s.strip_prefix([',', '.'])?;
    let (ms, _, s) = digits(s, 3)?;
    let s = s.trim_start_matches(|c: char| c.is_ascii_digit());
    Some((total(h, m, sec, ms, MS)?, s))
}

/// A WebVTT timestamp, as the W3C's "collect a WebVTT timestamp" reads one: `[HH:]MM:SS.mmm`,
/// hours of two or more digits, minutes and seconds of two and below 60, three digits of
/// milliseconds. The time and what follows it.
pub(crate) fn vtt(s: &str) -> Option<(i64, &str)> {
    let (first, first_len, s) = digits(s, 10)?;
    let (second, second_len, s) = digits(s.strip_prefix(':')?, 3)?;
    if second_len != 2 {
        return None;
    }
    let (h, m, sec, s) = if s.starts_with(':') || first_len != 2 || first > 59 {
        let (third, third_len, rest) = digits(s.strip_prefix(':')?, 3)?;
        if third_len != 2 {
            return None;
        }
        (first, second, third, rest)
    } else {
        (0, first, second, s)
    };
    let (ms, ms_len, s) = digits(s.strip_prefix('.')?, 4)?;
    if ms_len != 3 || m > 59 || sec > 59 {
        return None;
    }
    Some((total(h, m, sec, ms, MS)?, s))
}

/// An ASS time, `H:MM:SS.CC`: numbers between the colons, then any one character and the
/// hundredths as a whole number (so `.5` is 5 hundredths and `.123` 123), as ffmpeg reads them.
pub(crate) fn ass(s: &str) -> Option<i64> {
    let s = s.trim();
    let (h, _, s) = digits(s, 9)?;
    let (m, _, s) = digits(s.strip_prefix(':')?, 9)?;
    let (sec, _, s) = digits(s.strip_prefix(':')?, 9)?;
    let mut rest = s.chars();
    rest.next()?;
    let (cs, _, _) = digits(rest.as_str(), 9)?;
    total(h, m, sec, cs, CS)
}

/// `ms` milliseconds as a WebVTT timestamp: `MM:SS.mmm`, or `HH:MM:SS.mmm` from an hour on.
pub(crate) fn write_vtt(out: &mut String, ms: i64) {
    let ms = ms.max(0);
    let (h, m, s, ms) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    let text = if h > 0 {
        format!("{h:02}:{m:02}:{s:02}.{ms:03}")
    } else {
        format!("{m:02}:{s:02}.{ms:03}")
    };
    out.push_str(&text);
}

/// `cs` centiseconds as an ASS time, `H:MM:SS.CC`.
pub(crate) fn write_ass(out: &mut String, cs: i64) {
    let cs = cs.max(0);
    let (h, m, s, cs) = (cs / 360_000, cs / 6000 % 60, cs / 100 % 60, cs % 100);
    out.push_str(&format!("{h}:{m:02}:{s:02}.{cs:02}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_halves_away_from_zero() {
        assert_eq!(round(5 * MS, CS), 1);
        assert_eq!(round(4 * MS, CS), 0);
        assert_eq!(round(-5 * MS, CS), -1);
        assert_eq!(round(3_005 * MS, CS), 301);
    }

    #[test]
    fn reads_subrip_times() {
        assert_eq!(srt("00:00:01,500 -->"), Some((1_500 * MS, " -->")));
        assert_eq!(srt(" 1:02:03.5"), Some((3_723_005 * MS, "")));
        assert_eq!(srt("00:00:01,5009"), Some((1_500 * MS, "")));
        assert_eq!(srt("00:01,000"), None);
        assert_eq!(srt("aa:00:01,000"), None);
    }

    #[test]
    fn reads_webvtt_timestamps_as_the_spec_does() {
        assert_eq!(vtt("00:01.000 x"), Some((1_000 * MS, " x")));
        assert_eq!(vtt("01:00:00.250"), Some((3_600_250 * MS, "")));
        assert_eq!(vtt("100:00.000"), None);
        assert_eq!(vtt("100:00:00.000"), Some((360_000_000 * MS, "")));
        assert_eq!(vtt("00:60.000"), None);
        assert_eq!(vtt("00:01.00"), None);
        assert_eq!(vtt("0:01.000"), None);
        assert_eq!(vtt("00:01.0000"), None);
    }

    #[test]
    fn reads_ass_times_as_ffmpeg_does() {
        assert_eq!(ass("0:00:01.50"), Some(150 * CS));
        assert_eq!(ass(" 1:02:03.04 "), Some(372_304 * CS));
        assert_eq!(ass("0:00:01.5"), Some(105 * CS));
        assert_eq!(ass("0:00:01.123"), Some(223 * CS));
        assert_eq!(ass("0:0:3:00"), Some(300 * CS));
        assert_eq!(ass("0:00:01"), None);
        assert_eq!(ass("x"), None);
    }

    #[test]
    fn writes_times() {
        let mut out = String::new();
        write_vtt(&mut out, 61_005);
        out.push(' ');
        write_vtt(&mut out, 3_723_004);
        out.push(' ');
        write_ass(&mut out, 372_304);
        assert_eq!(out, "01:01.005 01:02:03.004 1:02:03.04");
    }
}
