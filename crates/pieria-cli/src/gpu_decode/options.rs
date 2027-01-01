//! Reading `pieria gpu-decode`'s arguments.

use std::ffi::OsString;

use super::{Api, process};

/// What the command was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    pub(crate) device: Option<usize>,
    pub(crate) api: Api,
    /// What to do to the pictures on the GPU before they're written.
    pub(crate) wanted: process::Wanted,
    /// The subtitles to burn in (`--subtitles`), the stream of them in a Matroska file
    /// (`--subtitle-stream`), and the folder of fonts to draw them with (`--fonts`).
    pub(crate) subtitles: Option<OsString>,
    pub(crate) subtitle_stream: Option<usize>,
    /// The video stream to decode from a Matroska or MP4 input, or, for an elementary stream,
    /// that of the Matroska file of `--subtitles` it came from (`--video-stream`).
    pub(crate) video_stream: Option<usize>,
    pub(crate) fonts: Option<OsString>,
    /// Nanoseconds added to each picture's time to find the subtitles it shows
    /// (`--subtitle-offset SECONDS`).
    pub(crate) subtitle_offset_ns: Option<i64>,
}

/// The most digits after the point `--subtitle-offset` takes: nanoseconds.
const NANOSECOND_DIGITS: usize = 9;

/// The nanoseconds in `text`, seconds written as digits with up to nine more after a point
/// (`12`, `12.000`, `0.041708333`), or `None` for anything else: a sign, an exponent, `NaN`,
/// `inf`, spaces, more than nine digits after the point, or more nanoseconds than an `i64`
/// holds (about 292 years).
pub(crate) fn seconds_ns(text: &str) -> Option<i64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || !digits(fraction) || fraction.len() > NANOSECOND_DIGITS {
        return None;
    }
    let scale = 10i64.pow(u32::try_from(NANOSECOND_DIGITS - fraction.len()).ok()?);
    let fraction = fraction.parse::<i64>().ok()?.checked_mul(scale)?;
    whole
        .parse::<i64>()
        .ok()?
        .checked_mul(1_000_000_000)?
        .checked_add(fraction)
}

/// Reads the arguments, or `None` where they aren't understood.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let [input, flags @ ..] = args else {
        return None;
    };
    let mut output = None;
    let mut device = None;
    let mut api = Api::Auto;
    let mut wanted = process::Wanted::default();
    let (mut subtitles, mut subtitle_stream, mut fonts) = (None, None, None);
    let mut video_stream = None;
    let mut subtitle_offset_ns = None;
    for pair in flags.chunks(2) {
        let [flag, value] = pair else { return None };
        match flag.to_str()? {
            "-o" => output = Some(value.clone()),
            "--subtitles" => subtitles = Some(value.clone()),
            "--fonts" => fonts = Some(value.clone()),
            "--subtitle-stream" => subtitle_stream = Some(value.to_str()?.parse().ok()?),
            "--video-stream" => video_stream = Some(value.to_str()?.parse().ok()?),
            "--subtitle-offset" => subtitle_offset_ns = Some(seconds_ns(value.to_str()?)?),
            "--device" => device = Some(value.to_str()?.parse().ok()?),
            "--api" => api = Api::named(value.to_str()?)?,
            other => {
                if !wanted.take(other, value.to_str()?)? {
                    return None;
                }
            }
        }
    }
    // Fonts, a subtitle stream and an offset are for subtitles only.
    let streams = fonts.is_some() || subtitle_stream.is_some();
    if (streams || subtitle_offset_ns.is_some()) && subtitles.is_none() {
        return None;
    }
    wanted.burn = subtitles.is_some();
    // Only Vulkan Video's decoders process pictures.
    if wanted.any() && matches!(api, Api::Vaapi | Api::Nvdec | Api::Cpu) {
        return None;
    }
    // Nor do those make interlaced pictures whole.
    if wanted.deinterlace {
        return None;
    }
    Some(Options {
        input: input.clone(),
        output: output?,
        device,
        api,
        wanted,
        subtitles,
        subtitle_stream,
        video_stream,
        fonts,
        subtitle_offset_ns,
    })
}
