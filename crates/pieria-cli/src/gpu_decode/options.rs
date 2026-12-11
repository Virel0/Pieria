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
    /// The video stream of a Matroska file the decoded stream came from (`--video-stream`).
    pub(crate) video_stream: Option<usize>,
    pub(crate) fonts: Option<OsString>,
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
    for pair in flags.chunks(2) {
        let [flag, value] = pair else { return None };
        match flag.to_str()? {
            "-o" => output = Some(value.clone()),
            "--subtitles" => subtitles = Some(value.clone()),
            "--fonts" => fonts = Some(value.clone()),
            "--subtitle-stream" => subtitle_stream = Some(value.to_str()?.parse().ok()?),
            "--video-stream" => video_stream = Some(value.to_str()?.parse().ok()?),
            "--device" => device = Some(value.to_str()?.parse().ok()?),
            "--api" => api = Api::named(value.to_str()?)?,
            other => {
                if !wanted.take(other, value.to_str()?)? {
                    return None;
                }
            }
        }
    }
    // Fonts and a stream are for subtitles only.
    let streams = fonts.is_some() || subtitle_stream.is_some() || video_stream.is_some();
    if streams && subtitles.is_none() {
        return None;
    }
    wanted.burn = subtitles.is_some();
    // Only Vulkan Video's decoders process pictures.
    if wanted.any() && matches!(api, Api::Vaapi | Api::Nvdec) {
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
    })
}
