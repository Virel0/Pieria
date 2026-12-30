//! Local files or host-served video with optional copied audio. The host gives each job a fresh,
//! private working directory, caps time, traffic and output, and owns cleanup.
use super::*;

/// Runs the command on its arguments (those after `transcode`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let options = options::options(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    options::check_starts(&options)?;
    let summary = transcode(&options)?;
    print_json(&summary)
}

/// Open a local file and run the same pipeline as the host command.
pub(super) fn transcode(o: &Options) -> Result<Summary, Failure> {
    let started = Instant::now();
    let source = open_audio(&o.file)?;
    from_source(o, &source, started)
}

/// Reads the host command's arguments: whether it takes batched reads, and the options.
pub(crate) fn host_options(flags: &[OsString]) -> Option<(bool, Options)> {
    let (batch, flags) = match flags {
        [first, rest @ ..] if first == "--batch-reads" => (true, rest),
        _ => (false, flags),
    };
    options::parse(&OsString::new(), &OsString::from("hls"), flags)
        .filter(|o| {
            !o.format().whole()
                && (!batch || o.audio.is_some())
                && o.subtitles.is_none()
                && o.fonts.is_none()
                && o.subtitle_stream.is_none()
                && o.audio
                    .as_ref()
                    .is_none_or(|a| a.codec == audio::Become::Copy)
        })
        .map(|o| (batch, o))
}

/// Transcode without a source path. HLS output goes in a new `hls` directory.
pub(crate) fn host(flags: &[OsString]) -> Result<(), Failure> {
    use crate::ranges::ReadWindow;
    let (batch, o) = host_options(flags).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    options::check_starts(&o)?;
    let window = if batch {
        ReadWindow::Batched
    } else if o.audio.is_some() {
        ReadWindow::Paired
    } else {
        ReadWindow::Video
    };
    crate::ranges::transcode(window, |source| {
        crate::locked::create_private_dir(&o.dir)
            .map_err(|_| Failure::new(1, "can't create the output folder"))?;
        let summary = from_source(&o, source, Instant::now())
            .map_err(|e| Failure::new(e.code, "can't transcode the source"))?;
        // Don't include driver strings, device names or timings in the host reply.
        Ok(summary.segments)
    })
}
